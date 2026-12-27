Comments: notes pinned to points of the model, shared by the person and the agent

They live in NAME.comments.json next to the design. The person pins them in the viewer
(`reopenscad open FILE` prints its link); the agent reads, answers and adds them on the command line.
`check` says when some are open.

  reopenscad comments case.reopenscad                      list open comments
  reopenscad comments case.reopenscad --all                resolved ones in full too
  reopenscad comments case.reopenscad --reply 3 "text"     answer comment #3
  reopenscad comments case.reopenscad --resolve 3 "text"   close it, with an optional last answer
  reopenscad comments case.reopenscad --reopen 3

Watch for comments while you work
  While the person has the viewer open they pin comments at any moment, and expect you to
  notice. Do not wait to be told:
  reopenscad comments case.reopenscad --wait     returns when a comment is added or changed
  - Start it in the background as soon as you begin work on a design, and start it again
    each time it returns. It prints the list, then exits.
  - If you cannot run a command in the background, run `reopenscad comments FILE` after
    every `check` and before you say you are done.
  - Answer every open comment: fix it and `--resolve ID "what changed"`, or `--reply` with a
    question. Never leave one unanswered.

Leaving a question for the person
  reopenscad comments case.reopenscad --add "Is 2 mm enough here?" --at 40,25,30 --part Lid
  - `--at x,y,z`: the point, in assembly coordinates (mm). A failing check prints one.
  - `--part NAME`: the part it is about. Without `--at` the comment sits at the middle of
    that part; without either, at the middle of the design.
  - `--state NAME`: the arrangement the point belongs to (default `assembled`).
  - The author is `agent`. It shows in the viewer at once.

Reading the list
  OPEN  1 open comment, 0 resolved
    #1  Lid at [40.0, 25.0, 30.0]   2026-12-25 10:00   user
        The lip is too thin here.
        > agent: Made it 2 mm; see check "lip is printable".
  - One at a time: --add, --reply, --resolve or --reopen.
  - `--json` gives every field (point, normal, state, replies, the design's time).
  - The file is plain JSON and belongs in version control with the design.
