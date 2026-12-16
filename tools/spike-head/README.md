# plugframe Spike Head

Spike for the `spike/audiosuite-head` branch, not to be merged: does Pro Tools take an AudioSuite render that starts
ahead of the selection? The plan and the checks are in muzium-docs, `audio/plugframe/RELEASE_PLAN.md`.

Two bundles of the same plugin, installed side by side:

- `plugframe Spike Head`: the processing AudioSuite plugin with handles.
- `plugframe Spike Head NH` (`tools/spike-head-nohandles`): the same, without handles (`disable-handles = true`).

Each has a latency of 100 ms. Pre-echo (on by default) adds the input undelayed at half its level, so each sound is
heard 100 ms early, and declares that as its head. Echo repeats the output 50 ms later, its tail.

```sh
cargo plugframe aax --release -p plugframe-spike-head
cargo plugframe aax --release -p plugframe-spike-head-nohandles
```

Sign them with PACE for the retail Pro Tools as the runbook says. Both log their renders to
`~/Library/Logs/plugframe Spike Head/plugframe Spike Head.log`, in lines starting `spike:` and the effect's id
(`dev.plugframe.spike.head` or `dev.plugframe.spike.head.nohandles`):
`TranslateOutputBounds` with the bounds it got and gave, `PreRender` with the input range and the source and output
bounds, the first `RenderAudio` with `GetLocation` and `GetDstStart`, and what `GetAudio` gave ahead of the selection.
