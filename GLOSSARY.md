# herdr fork: agent sidebar

The words this fork uses for what the agent sidebar shows about each agent pane,
so a request like "show the session name" points at one thing.

## Cards and rows

**Card**:
The block of rows the sidebar draws for one agent pane.
_Avoid_: entry, item

**Folded row**:
The single line a **Card** shows while its space is folded.
_Avoid_: collapsed row, 折りたたみ表示

**Background shell count**:
How many shells an agent keeps running in the background, shown as `1 shell`
for every agent. Codex calls these background terminals.
_Avoid_: shell1, background terminal

## Naming a session

**Session title**:
The short name that tells the user what an agent pane is working on.
_Avoid_: session name, topic

**Terminal title**:
The title the program in a pane writes to its terminal. Claude Code writes its
**Session title** there; Agy and plain shells leave the current folder.
_Avoid_: window title

**Conversation title**:
The name Agy gives its own conversation, for example `Reply Study Command`. It
may be empty, and it is Agy's **Session title** when it is not.
_Avoid_: Agy title

**Topic**:
The last instruction the user typed to an agent.
_Avoid_: title, prompt summary
