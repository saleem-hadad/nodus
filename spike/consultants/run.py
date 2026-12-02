#!/usr/bin/env python3
"""Starts `claude` the way Nodus starts a card (launch.rs `command_for`), with
the spike's plugins and a hook logger in place of Nodus's hooks.

    run.py <name> --prompt-file F [--print] [--plugin shared|live]
           [--extra-plugin project|same-name ...] [--mode auto] [--model M]
           [--cwd DIR] [--resume SID] [--add-dir DIR]

--print runs `claude -p --output-format stream-json`, timestamping each line
into <logs>/<name>.stream; otherwise it starts an interactive claude in a tmux
session called <name>, as a card's PTY is. Hooks go to <logs>/<name>.hooks.
The board tools are Nodus's own MCP server under this ticket's session id, so
only read-only ones are allowed and the rest are disallowed: a test session
can't finish this ticket or change the board.
"""

import argparse
import json
import os
import shlex
import subprocess
import sys
import time
import uuid

HERE = os.path.dirname(os.path.abspath(__file__))
SCRATCH = os.environ.get("SPIKE_SCRATCH", os.path.join(HERE, ".scratch"))
PLUGINS = os.path.join(SCRATCH, "plugins")
LOGS = os.path.join(SCRATCH, "logs")
LIVE_PLUGIN = os.path.expanduser("~/Library/Application Support/Nodus/claude-plugin")
CLAUDE = os.environ.get("SPIKE_CLAUDE", "claude")

# BOARD_MCP_CONFIG, byte for byte.
MCP = ('{"mcpServers":{"nodus":{"type":"http","url":"http://127.0.0.1:${NODUS_PORT}/mcp",'
       '"headers":{"Authorization":"Bearer ${NODUS_TOKEN}","X-Nodus-Session":"${NODUS_SESSION}"}}}}')
READ_ONLY_TOOLS = ["list_rails", "list_board", "list_notes", "list_projects", "list_views",
                   "get_view", "look_at_board", "list_sessions"]
WRITING_TOOLS = ["finish_ticket", "add_tickets", "delete_ticket", "archive_self", "ask", "create_doc",
                 "create_frame", "create_note", "create_project", "create_rail", "create_session",
                 "create_view", "draw_on_board", "erase_from_board", "open_doc", "show_page",
                 "show_visual", "update_drawing", "update_note", "update_view", "set_needs",
                 "split_ticket", "let_through", "set_pace", "retry_ticket", "message_session",
                 "start_session", "archive_sessions", "goal_update", "goal_finish", "reply_to_comment",
                 "create_ticket"]
EVENTS = ["SessionStart", "UserPromptSubmit", "PreToolUse", "PostToolUse", "PermissionRequest",
          "Notification", "Stop", "SessionEnd", "SubagentStart", "SubagentStop", "StopFailure"]
# What a card's process must not inherit from the session running this script.
STRIP = ["CLAUDECODE", "CLAUDE_CODE_SESSION_ID", "CLAUDE_CODE_MESSAGING_SOCKET",
         "CLAUDE_CODE_MESSAGING_TOKEN", "CLAUDE_CODE_CHILD_SESSION", "CLAUDE_PID",
         "CLAUDE_CODE_ENTRYPOINT", "CLAUDE_CODE_SESSION_ATTENDED", "CLAUDE_EFFORT",
         "CLAUDE_CODE_EXECPATH", "NODUS_HOOK_CONFIG", "AI_AGENT"]


def settings():
    hook = os.path.join(HERE, "hooklog.sh")
    hooks = {e: [{"hooks": [{"type": "command", "command": f"{shlex.quote(hook)} {e}", "timeout": 5}]}]
             for e in EVENTS}
    return json.dumps({"hooks": hooks})


def main():
    p = argparse.ArgumentParser()
    p.add_argument("name")
    p.add_argument("--prompt-file")
    p.add_argument("--print", action="store_true")
    p.add_argument("--plugin", default="shared", choices=["shared", "live", "none"])
    p.add_argument("--extra-plugin", action="append", default=[])
    p.add_argument("--mode", default="auto")
    p.add_argument("--model")
    p.add_argument("--cwd", default=os.getcwd())
    p.add_argument("--resume")
    p.add_argument("--add-dir", action="append", default=[])
    p.add_argument("--read-only", action="store_true", help="disallow Edit, Write and NotebookEdit")
    p.add_argument("--append-system-prompt-file", help="a line Nodus could add, standing in for its MCP instructions")
    a = p.parse_args()

    os.makedirs(LOGS, exist_ok=True)
    prompt = ""
    if a.prompt_file:
        with open(a.prompt_file) as f:
            prompt = f.read().strip()
    sid = a.resume or str(uuid.uuid4())
    args = [CLAUDE]
    if a.print:
        args += ["-p", "--output-format", "stream-json", "--verbose"]
    args += ["--resume", sid] if a.resume else ["--session-id", sid]
    args += ["--name", a.name, "--permission-mode", a.mode]
    if a.model:
        args += ["--model", a.model]
    args += ["--mcp-config", MCP, "--allowedTools"] + [f"mcp__nodus__{t}" for t in READ_ONLY_TOOLS]
    args += ["--disallowedTools"] + [f"mcp__nodus__{t}" for t in WRITING_TOOLS]
    if a.read_only:
        args += ["Edit", "Write", "NotebookEdit"]
    if a.plugin == "live":
        args += ["--plugin-dir", LIVE_PLUGIN]
    elif a.plugin == "shared":
        args += ["--plugin-dir", os.path.join(PLUGINS, "shared")]
    for extra in a.extra_plugin:
        args += ["--plugin-dir", os.path.join(PLUGINS, extra)]
    for d in a.add_dir:
        args += ["--add-dir", d]
    if a.append_system_prompt_file:
        with open(a.append_system_prompt_file) as f:
            args += ["--append-system-prompt", f.read().strip()]
    args += ["--settings", settings()]
    if prompt:
        args += ["--", prompt]

    env = {k: v for k, v in os.environ.items() if k not in STRIP}
    env["SPIKE_LOG"] = os.path.join(LOGS, f"{a.name}.hooks")
    with open(os.path.join(LOGS, f"{a.name}.session"), "a") as f:
        f.write(f"{int(time.time() * 1000)} {sid} {a.cwd}\n")
    with open(os.path.join(LOGS, f"{a.name}.argv"), "w") as f:
        f.write(json.dumps(args, indent=1))
    print(f"session {sid}", flush=True)

    if a.print:
        out = open(os.path.join(LOGS, f"{a.name}.stream"), "a")
        start = time.time()
        proc = subprocess.Popen(args, cwd=a.cwd, env=env, stdout=subprocess.PIPE, text=True)
        for line in proc.stdout:
            out.write(f"{int(time.time() * 1000)} {line}")
            out.flush()
        proc.wait()
        print(f"exit {proc.returncode} after {time.time() - start:.1f}s")
    else:
        keep = ("SPIKE_LOG", "NODUS_PORT", "NODUS_TOKEN", "NODUS_SESSION", "PATH", "HOME")
        envs = " ".join(f"{k}={shlex.quote(v)}" for k, v in env.items() if k in keep)
        unset = " ".join(f"-u {k}" for k in STRIP)
        cmd = f"env {unset} {envs} {' '.join(shlex.quote(x) for x in args)}"
        subprocess.run(["tmux", "new-session", "-d", "-s", a.name, "-x", "180", "-y", "50", "-c", a.cwd, cmd],
                       check=True)
        print(f"tmux {a.name}")


if __name__ == "__main__":
    sys.exit(main())
