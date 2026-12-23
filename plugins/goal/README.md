# /goal

A Sakana Code plugin that keeps working until an objective is met, instead of
stopping after each reply.

| Command | What it does |
| --- | --- |
| `/goal <objective>` | Set a goal and start on it |
| `/goal` | Show the goal, its status and the turns used |
| `/goal pause` | Stop at the next step |
| `/goal resume` | Continue, with a full set of turns |
| `/goal clear` | Drop the goal |

Write the objective so that it can be checked: `/goal make cargo test pass
without skipping tests`, not `/goal improve the code`.

## When it stops

- **Done.** The model reports the goal met, with evidence, and a separate model
  call at the end of the turn agrees. The reviewer sees the goal, the claim and
  the last 8 tool calls with the end of their real output. If it disagrees, its
  reason starts the next turn. It can still be wrong.
- **Blocked.** The model needs something from you.
- **Out of turns.** 25 by default.
- **Paused.** By `/goal pause`, by `Esc`, when the review itself failed, or when
  the session stopped working on it: it was closed, or a turn ended in an error.
  `/goal resume` picks it up.

## Limits

- A command sent while a turn runs is read at the model's next step, and its
  answer ends that turn. The goal then goes on with the next one.
- `Esc` during the review takes effect once the reviewer has answered.
- Quitting during the review loses the goal: the host drops a module's state
  when a call into it is cut off. Set the goal again after reopening.

The reviewer's tokens come on top of the session's shown usage.

## Settings

In a project's `.sakana/config.toml`:

```toml
[runtime.middleware_activation.modules]
"@zaalipro/goal" = false   # turn it off here
```

`max_turns` and `review` are in `manifest.toml`, under `[parameters]`.

## Build and install

Needs stable Rust with the `wasm32-wasip1` target and `cargo-component`. From
the repository root:

```sh
cargo test --manifest-path plugins/goal/Cargo.toml
cargo run --manifest-path cli/Cargo.toml -- module build plugins/goal/manifest.toml
```

Then copy `manifest.toml` and `goal.wasm` into
`<config dir>/ai.sakana.sakanacode/wasm_middleware/goal/`, where the config dir
is `~/Library/Application Support` on macOS and `~/.config` on Linux. Remove
that `goal` directory to uninstall.
