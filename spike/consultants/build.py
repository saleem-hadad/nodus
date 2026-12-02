#!/usr/bin/env python3
"""Builds the spike's UX consultant from ux/{brain,lessons,rules}.md.

    build.py [--live] [--stamp S] [--remove-live]

Writes, under $SPIKE_SCRATCH/plugins:
  shared/   a copy of Nodus's own plugin (`nodus`) plus
              agents/consult-ux.md       brain inlined          -> nodus:consult-ux
              agents/consult-ux-read.md  brain read from <data> -> nodus:consult-ux-read
  project/  a second plugin, kept per project (`consultants`)
              agents/ux.md               brain inlined          -> consultants:ux
  same-name/ a second plugin also called `nodus`, to see whether two merge
              agents/ux.md                                      -> ?
and the brain and lessons into Nodus's data folder,
<userData>/consultants/<project id>/ux/{brain,lessons}.md, for the read variant.
--live also writes agents/consult-ux.md into Nodus's live plugin folder, which
every session Nodus starts from then on loads; --remove-live takes it out.
"""

import argparse
import json
import os
import shutil

HERE = os.path.dirname(os.path.abspath(__file__))
USER_DATA = os.path.expanduser("~/Library/Application Support/Nodus")
NODUS_PLUGIN = os.path.join(USER_DATA, "claude-plugin")
PROJECT_ID = "74eca52d-a9c9-4bc7-b0eb-95da576d448b"  # the `nodus` project on this board
DATA = os.path.join(USER_DATA, "consultants", PROJECT_ID)
SCRATCH = os.environ.get("SPIKE_SCRATCH", os.path.join(HERE, ".scratch"))
PLUGINS = os.path.join(SCRATCH, "plugins")
TOOLS = "Read, Grep, Glob, ToolSearch, mcp__nodus__list_rails"


def read(name):
    with open(os.path.join(HERE, "ux", name)) as f:
        return f.read().strip()


def ask_me_about(brain):
    for line in brain.splitlines():
        if line.startswith("Ask me about:"):
            return line[len("Ask me about:"):].strip()
    raise SystemExit("brain.md has no 'Ask me about:' line")


def owner(brain):
    for line in brain.splitlines():
        if line.startswith("Owner:"):
            return line[len("Owner:"):].strip()
    raise SystemExit("brain.md has no 'Owner:' line")


def description(brain):
    return (
        f"UX consultant for this project, written by {owner(brain).split(' (')[0]}. Ask me about: {ask_me_about(brain)}. "
        "Consult me mid-work when your task touches any of these, instead of guessing or stopping to ask the user, "
        "or when the user tells you to. I only read, and say where each answer comes from."
    )


def inline_prompt(brain, rules, lessons, stamp):
    out = f"{rules}\n\n## Your brain\n\n{brain}\n\n## Lessons your owner accepted\n\n{lessons}\n"
    if stamp:
        out += f"\nBuild stamp: {stamp}\n"
    return out


def read_prompt(rules, stamp):
    brain = os.path.join(DATA, "ux", "brain.md")
    lessons = os.path.join(DATA, "ux", "lessons.md")
    out = (
        f"{rules}\n\n## Your brain\n\n"
        f"Before anything else, Read your brain, {brain}, and the lessons your owner accepted, {lessons}. "
        "They are your owner's own thinking: your first source.\n"
    )
    if stamp:
        out += f"\nBuild stamp: {stamp}\n"
    return out


def agent_file(name, desc, prompt):
    # Plugin agents take the same frontmatter as ~/.claude/agents/*.md.
    front = [
        "---",
        f"name: {name}",
        f"description: {json.dumps(desc)}",
        f"tools: {TOOLS}",
        "model: opus",
        "---",
    ]
    return "\n".join(front) + "\n\n" + prompt


def write(path, text):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    tmp = f"{path}.{os.getpid()}.tmp"
    with open(tmp, "w") as f:
        f.write(text)
    os.replace(tmp, path)


def manifest(name):
    return json.dumps({"name": name, "version": "0.0.1",
                       "description": "This project's consultants, kept by Nodus."}, indent=2) + "\n"


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--live", action="store_true")
    p.add_argument("--remove-live", action="store_true")
    p.add_argument("--stamp", default="")
    a = p.parse_args()
    live_agent = os.path.join(NODUS_PLUGIN, "agents", "consult-ux.md")
    if a.remove_live:
        if os.path.exists(live_agent):
            os.remove(live_agent)
        agents_dir = os.path.dirname(live_agent)
        if os.path.isdir(agents_dir) and not os.listdir(agents_dir):
            os.rmdir(agents_dir)
        print(f"removed {live_agent}")
        return

    brain, rules, lessons = read("brain.md"), read("rules.md"), read("lessons.md")
    desc = description(brain)
    inline = agent_file("consult-ux", desc, inline_prompt(brain, rules, lessons, a.stamp))

    shared = os.path.join(PLUGINS, "shared")
    os.makedirs(PLUGINS, exist_ok=True)
    if not os.path.isdir(shared):
        shutil.copytree(NODUS_PLUGIN, shared, ignore=shutil.ignore_patterns("agents"))
    write(os.path.join(shared, "agents", "consult-ux.md"), inline)
    write(os.path.join(shared, "agents", "consult-ux-read.md"),
          agent_file("consult-ux-read", desc, read_prompt(rules, a.stamp)))

    project = os.path.join(PLUGINS, "project")
    write(os.path.join(project, ".claude-plugin", "plugin.json"), manifest("consultants"))
    write(os.path.join(project, "agents", "ux.md"),
          agent_file("ux", desc, inline_prompt(brain, rules, lessons, a.stamp)))

    same = os.path.join(PLUGINS, "same-name")
    write(os.path.join(same, ".claude-plugin", "plugin.json"), manifest("nodus"))
    write(os.path.join(same, "agents", "ux.md"),
          agent_file("ux", desc, inline_prompt(brain, rules, lessons, a.stamp)))

    write(os.path.join(DATA, "ux", "brain.md"), brain + "\n")
    write(os.path.join(DATA, "ux", "lessons.md"), lessons + "\n")
    if a.live:
        write(live_agent, inline)
        print(f"live: {live_agent}")
    print(f"built {PLUGINS} (stamp {a.stamp or '-'}) and {DATA}/ux")


if __name__ == "__main__":
    main()
