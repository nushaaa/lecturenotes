# lecture-notes

Work in progress. This is a personal learning space for Rust and GUI experiments — nothing here is polished or finished yet.

## What's in here

- `gpui-button-app` — a tiny Rust app built with `gpui-kit`. It opens a window with a single "Click me" button and prints `Button clicked!` to the console each time you click it.

## Building and running

On Windows, this uses the MSVC Rust toolchain (`stable-x86_64-pc-windows-msvc`) and Visual Studio C++ Build Tools:

```powershell
rustup default stable-x86_64-pc-windows-msvc
cd gpui-button-app
cargo build
cargo run
```

More examples and notes may be added as the project grows.

## License

MIT — see [LICENSE](LICENSE).
