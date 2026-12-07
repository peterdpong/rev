# Sift
Sift is a desktop app for code review and revisions with coding agents.

For any bug, idea, or feedback, please [open a GitHub issue](https://github.com/peterdpong/sift/issues/new).

> [!NOTE]
> Sift is in active development and currently not stable.

With Sift you should be able to
- Review code changes.
- Ask questions to local coding agents and gain understanding about the code change.
- Propose revisions to the code change and send them to be applied by local coding agents.

Run `npm start`, then choose **Open Folder…** (or press **⌘O**) to load a local Git repository. Sift starts with an empty window until you open a folder.

You can also open a repository directly with `npm start -- --repo /path/to/repo`. Add `--base main` to choose the comparison base, or `--working` to review uncommitted changes.

