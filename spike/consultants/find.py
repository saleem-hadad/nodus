#!/usr/bin/env python3
"""Finds the consultations in an asker's transcript, as T-84 would (f), and
times them (g).

    find.py <session transcript .jsonl>

A consultation starts with an Agent call whose subagent_type is a
consultant's (`nodus:consult-*`); its result names the copy (`agentId`), and
the copy's own transcript is `<session>/subagents/agent-<agentId>.jsonl`, its
meta file saying the same agentType. Each later round is a SendMessage whose
`to` is that agentId (its result says `resumedAgentId`). A round's answer
comes back either as the Agent call's result (foreground, `-p`) or as a
`<agent-message from="<agentId>">` hand-back the asker's next turn starts
with (background, every interactive session in Claude Code 2.1.281). Each
answer ends with a <consultation> block.
"""

import json
import os
import re
import sys
from datetime import datetime

BLOCK = re.compile(r"<consultation>(.*?)</consultation>", re.S)


def ts(s):
    return datetime.fromisoformat(s.replace("Z", "+00:00")).timestamp()


def text_of(content):
    if isinstance(content, str):
        return content
    out = []
    for b in content or []:
        if b.get("type") == "text":
            out.append(b["text"])
        elif b.get("type") == "tool_result":
            out.append(text_of(b.get("content")))
    return "\n".join(out)


def closing(text):
    m = BLOCK.findall(text or "")
    if not m:
        return None
    block = {"settled": None, "lessons": [], "assumptions": []}
    for line in m[-1].strip().splitlines():
        key, _, value = line.strip().partition(":")
        value = value.strip()
        if key == "settled":
            block["settled"] = value
        elif key == "lesson":
            block["lessons"].append(value)
        elif key == "assumption":
            block["assumptions"].append(value)
    return block


def main():
    path = sys.argv[1]
    lines = [json.loads(l) for l in open(path) if l.strip()]
    sub = os.path.join(path[: -len(".jsonl")], "subagents")
    calls = {}  # tool_use_id -> consultation
    by_agent = {}
    rounds = []
    for o in lines:
        m = o.get("message") or {}
        if o.get("type") == "assistant":
            for b in m.get("content") or []:
                if b.get("type") != "tool_use":
                    continue
                inp = b.get("input") or {}
                if b["name"] == "Agent" and str(inp.get("subagent_type", "")).startswith("nodus:consult"):
                    calls[b["id"]] = {"type": inp["subagent_type"], "asked": o["timestamp"], "round": 1}
                elif b["name"] == "SendMessage":
                    calls[b["id"]] = {"to": inp.get("to"), "asked": o["timestamp"], "send": True}
        elif o.get("type") == "user":
            r = o.get("toolUseResult")
            c = m.get("content")
            if isinstance(c, list):
                for b in c:
                    if b.get("type") == "tool_result" and b.get("tool_use_id") in calls:
                        call = calls[b["tool_use_id"]]
                        if isinstance(r, dict):
                            agent = r.get("agentId") or r.get("resumedAgentId")
                            if call.get("send") and agent is None and call.get("to") in by_agent:
                                agent = call["to"]
                            if call.get("send") and agent not in by_agent:
                                continue
                            call["agent"] = agent
                            # A resumed copy runs as the first did; an interactive SendMessage
                            # comes back at once with resumedAgentId, its answer a hand-back later.
                            call["async"] = r.get("isAsync", False) or bool(r.get("resumedAgentId"))
                            if not call["async"] and not call.get("send"):
                                call["answered"] = o["timestamp"]
                                call["answer"] = text_of(r.get("content")) if r.get("content") else text_of(b.get("content"))
                            by_agent.setdefault(agent, []).append(call)
                            rounds.append(call)
            text = text_of(c)
            hb = re.search(r'<agent-message from="([^"]+)">', text or "")
            if hb and hb.group(1) in by_agent:
                pending = [x for x in by_agent[hb.group(1)] if "answered" not in x]
                if pending:
                    pending[0]["answered"] = o["timestamp"]
                    pending[0]["answer"] = text
    for agent, rs in by_agent.items():
        meta = os.path.join(sub, f"agent-{agent}.meta.json")
        meta = json.load(open(meta)) if os.path.exists(meta) else {}
        tx = os.path.join(sub, f"agent-{agent}.jsonl")
        n = sum(1 for _ in open(tx)) if os.path.exists(tx) else 0
        print(f"consultation {rs[0]['type']} copy {agent}: meta agentType={meta.get('agentType')} "
              f"requestShape={meta.get('requestShape')}, transcript {n} lines, {len(rs)} round(s)")
        for i, r in enumerate(rs, 1):
            took = f"{ts(r['answered']) - ts(r['asked']):.0f}s" if "answered" in r else "no answer yet"
            how = "SendMessage" if r.get("send") else "Agent"
            print(f"  round {i} ({how}, {'background' if r.get('async') else 'foreground'}): {took}")
            block = closing(r.get("answer"))
            if block:
                print(f"    settled: {block['settled']}; {len(block['lessons'])} lesson(s), "
                      f"{len(block['assumptions'])} assumption(s)")
                for a in block["assumptions"]:
                    print(f"      assumption: {a[:160]}")
            elif "answer" in r:
                print("    no closing block")


if __name__ == "__main__":
    main()
