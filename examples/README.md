# Example inputs

Small fixtures for trying the app out by hand.

| files | shows |
| --- | --- |
| `config_before.rs` `config_after.rs` | code: syntax highlighting and within-line highlighting (character-level by default) |
| `config_variant.rs` | a third panel, to try choosing the baseline and switching tabs |
| `motivation_draft1.txt` `motivation_draft2.txt` | prose: within-line highlighting (character-level by default), correctly left without syntax colour |

```sh
cargo run --release -- examples/config_before.rs examples/config_after.rs
```
