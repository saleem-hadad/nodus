# Spike: consultant agents (T-82)

Thrown away with its draft pull request; never merged. The findings are in the pull request's description.

- `ux/brain.md`, `ux/lessons.md`: a UX consultant written by hand from docs/specs/15-motion.md, the views design guide (crates/nodus-views/src/page/) and the restrained-colour rule. `ux/rules.md`: how every copy answers (sources, where each point came from, assumptions, the closing block).
- `build.py`: turns them into Claude Code agents. `nodus:consult-ux` has its brain inlined; `nodus:consult-ux-read` reads it from Nodus's data folder. Also builds a per-project plugin (`consultants:ux`) and a second plugin also named `nodus` (`nodus:ux`), and writes the brain into `<userData>/consultants/<project id>/ux/`. `--live` puts the agent into Nodus's live plugin folder and `--remove-live` takes it out again. `built/` holds the two agent files as built.
- `run.py`: starts `claude` with a card's arguments (launch.rs `command_for`), interactive in tmux or `-p`. Hooks go to `hooklog.sh` instead of Nodus, board tools are read-only, and `--read-only` takes away Edit and Write.
- `find.py`: finds the consultations in an asker's transcript (the Agent call, SendMessage rounds, hand-backs, the subagents folder), times them and reads each closing block.
- `crates/nodus-sessions/tests/spike_consult_replay.rs`: replays a `hooklog.sh` log through the real `StatusMachine` and prints the card's status at every hook. A rail judges its ticket when that status turns `done`.

```sh
export SPIKE_SCRATCH=<scratch dir>
python3 spike/consultants/build.py --stamp v1
python3 spike/consultants/run.py b1 --read-only --prompt-file <prompt>      # tmux session b1
python3 spike/consultants/find.py ~/.claude/projects/<project>/<session id>.jsonl
SPIKE_HOOKS=$SPIKE_SCRATCH/logs/b1.hooks cargo test -p nodus-sessions --test spike_consult_replay -- --nocapture
```
