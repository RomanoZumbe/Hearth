# Getting started

## A web plugin

A folder named like the plugin's id:

```
hello/
  plugin.toml
  web/main.js
```

`plugin.toml`:

```toml
id = "hello"
name = "Hello"
version = "1.0.0"
hearth = 1
description = "A page that says hello"
permissions = []

[frontend]
entry = "web/main.js"

[settings]
greeting = { kind = "text", label = "Greeting", default = "Hello", max = 40 }
```

`web/main.js` exports `activate(hearth)`:

```js
export function activate(hearth) {
  const { h, icon } = hearth.ui;
  hearth.routes.add("page", {
    title: "Hello", icon: "music", nav: true,
    render: (view) => view.append(h("h1", {}, hearth.settings.values().greeting)),
  });
  hearth.slots.add("player.buttons", () =>
    h("a", { class: "icon-btn sm", href: "#/p/hello/page", title: "Hello" }, icon("music")));
}
```

Everything under `web/` is served at `/plugins/<id>/web/…` while the plugin is on, so the
module can import its other files with relative paths. An optional `deactivate()` export
runs when the plugin is switched off; what it registered through `hearth` is removed either way.

## Installing it

- Copy the folder into Hearth's plugins folder (`plugins_dir` in `hearth.toml`, `plugins/` by
  default), or zip it and use **Upload .zip** in Settings → Plugins. The zip may hold the files
  at its top or inside one folder. Limits: 30 MB zipped, 60 MB unpacked, 2000 files; no links,
  no encryption, no zip64.
- In Settings → Plugins, switch it on and approve its permissions. An update that asks for more
  permissions stays off until they are approved again.
- Hearth re-reads the plugins folder when Settings → Plugins is opened. A changed `web/main.js`
  needs a page reload in the browser.

While developing: a plugin whose `activate` throws is left out, and the error is shown in its
row. `#/?noplugins` opens the app without any plugins.

## A server part in Rust

A server part is a WebAssembly module built with [Extism](https://extism.org)'s plug-in kit.
Any language Extism supports works; for Rust, [`crates/hearth-plugin`](../../crates/hearth-plugin)
wraps everything.

Add to the plugin folder:

```
hello/
  Cargo.toml
  src/lib.rs
```

`Cargo.toml`:

```toml
[package]
name = "hello"
version = "1.0.0"
edition = "2021"

[lib]
crate-type = ["cdylib"]

[dependencies]
hearth-plugin = { path = "../../crates/hearth-plugin" }   # the path to Hearth's SDK crate

[profile.release]
opt-level = "s"
lto = true
strip = true
```

`src/lib.rs`:

```rust
use hearth_plugin::*;

#[plugin_fn]
pub fn init(_: String) -> FnResult<()> {
    info("hello is running");
    Ok(())
}

#[plugin_fn]
pub fn on_event(input: String) -> FnResult<()> {
    if let Event::PlayEnded { play } = event(&input)? {
        if play.counted == Some(true) {
            let n = kv::get(Scope::Shared, "plays")?.as_i64().unwrap_or(0) + 1;
            kv::set(Scope::Shared, "plays", &n.into())?;
        }
    }
    Ok(())
}
```

And in `plugin.toml`:

```toml
permissions = ["events", "storage"]

[backend]
wasm = "plugin.wasm"
```

Build it for `wasm32-unknown-unknown` and put the module next to `plugin.toml` as
`plugin.wasm`. [`tools/build_wasm_plugins.sh`](../../tools/build_wasm_plugins.sh) does that in
Docker (nothing to install but Docker):

```sh
tools/build_wasm_plugins.sh path/to/hello
```

Without arguments it builds the example and test plugins. With a Rust toolchain of your own:
`cargo build --release --target wasm32-unknown-unknown`, then copy
`target/wasm32-unknown-unknown/release/hello.wasm` to `plugin.wasm`.

When the plugin is switched on, its row in Settings → Plugins shows whether the server part
runs, how many events and calls it handled, its log (what `info`/`warn`/`error` wrote) and its
last error.

Next: [the manifest](manifest.md), [the web part](frontend-api.md), [the server part](backend.md).
