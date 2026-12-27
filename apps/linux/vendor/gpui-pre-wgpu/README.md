# gpui-pre-wgpu 0.3.16, changed

This is [gpui-pre-wgpu](https://crates.io/crates/gpui-pre-wgpu) (Apache-2.0) with one change, in
`src/cosmic_text_system.rs`: a variable font can be drawn in each of its weights. As released, it only has the one
it has by itself, so with the font of GNOME, Adwaita Sans, nothing is bold.

`[patch.crates-io]` in Quire's `Cargo.toml` puts it in place of the released one. It has to go up in version together
with GPUI, and can go once GPUI does this itself.
