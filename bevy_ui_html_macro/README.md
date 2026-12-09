# bevy_ui_html_macro

Procedural macro backend for [`bevy_ui_html`](../bevy_ui_html/), which lets you write Bevy UI with HTML/JSX-like markup.

**Don't depend on this crate directly.** Use `bevy_ui_html`, which re-exports these macros along with the runtime types they expand to (`HtmlBundle`, `HtmlComponent`, `HtmlAttributes`). The full syntax and attribute reference lives in the `bevy_ui_html` crate docs.

## Exports

| Item | Kind | Output |
|------|------|--------|
| `html_bundle!` | function-like macro | An `impl Bundle` (component tuple with `Children::spawn(...)`) |
| `html!` | function-like macro | An `impl Scene` built with `bsn!`, for `spawn_scene` |
| `HtmlComponent` | derive | Implements `bevy_ui_html::HtmlComponent` for unit structs and enums so they can be used as tags |

```rust
use bevy::prelude::*;
use bevy_ui_html::{html, html_bundle};

fn bundle_ui() -> impl Bundle {
    html_bundle! {
        <div padding="10px" background-color="black">
            "Hello, Bevy!"
        </div>
    }
}

fn setup(mut commands: Commands) {
    commands.spawn_scene(html! {
        <div padding="10px">"Hello, Bevy!"</div>
    });
}
```

## Features

Enable these through `bevy_ui_html`, which forwards them here.

| Feature | Effect |
|---------|--------|
| `propagate` | Wraps `TextFont` in `Propagate<TextFont>` so font settings inherit down to child text, like CSS |
| `feathers` | Maps `<button>`, `<input type="checkbox">`, and `<input type="radio">` to Bevy Feathers widgets |

## Implementation Notes

- Markup is parsed with [`rstml`](https://github.com/rs-tml/rstml), currently from a fork (`ekwoka/rstml`, branch `allow-attributes-starting-with-at`) that permits attributes beginning with `@`.
- Generated code uses fully qualified `::bevy::...` paths, so callers don't need any particular imports in scope.
- Tests live in `bevy_ui_html/tests/` since a proc-macro crate can't exercise its own output.
