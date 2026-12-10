# Parser fuzzing

The parsers of what hosts and users hand a plugin: a state, from a session or a preset file, and settings as text, from
a user's preset file.

```sh
rustup toolchain install nightly --profile minimal
cargo +nightly install cargo-fuzz --version 0.13.2 --locked
cd fuzz
cargo +nightly fuzz run state corpus/state seeds/state -- -max_total_time=60
cargo +nightly fuzz run settings corpus/settings seeds/settings -- -max_total_time=60
```

| Target | Production boundary and oracle |
|---|---|
| `state` | `state::decode` takes any bytes without panicking, and what it decodes, encoded again, decodes to the same state; `state::decompress` never gives more than its limit |
| `settings` | `Settings::from_text` reads any text; what it read writes back as text that reads as the same settings |

The seeds in `seeds/` are inputs of each kind that parse; cargo-fuzz keeps what it finds in `corpus/` and failures in
`artifacts/`, which are not committed. `cargo test` reads every seed too, as the targets do, and checks what the seeds
parse to (`crates/plugframe/tests/seeds.rs`). When a failure is fixed, keep its minimized input among the seeds and add a
test of what it showed beside the parser.
