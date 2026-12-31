# Move whole tabs even when starting from an agent card

An agent card represents one pane, but the user may be working with a shell
or another agent beside it. Moving just that pane would break the split layout
and make the result depend on which sidebar section the user clicked.
Both entry points therefore select whole tabs, and the picker shows the other
panes that will move with each tab.
