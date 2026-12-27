# gpui-pre-wgpu 0.3.16, changed

This is [gpui-pre-wgpu](https://crates.io/crates/gpui-pre-wgpu) (Apache-2.0) with these changes:

- A variable font can be drawn in each of its weights. As released, it only has the one it has by itself, so with the
  font of GNOME, Adwaita Sans, nothing is bold. This is in `src/cosmic_text_system.rs`.
- Glyphs in version 1 of COLR are drawn, in `src/color_glyphs.rs`. The emoji font of Fedora only has these, and as
  released all of its emoji are blank.
- A font of emoji can be asked for by its name, though it has no letters. As released, the heart and others that fonts
  for text have too come from those, without colour. Within text it is the first choice for whatever is an emoji.
- Everything is drawn from back to front. As released, plain opaque surfaces are drawn first, apart from the rest and with
  a depth buffer. On some systems these go missing, so that one sees through the window. This is in `src/shaders.wgsl`
  and `src/wgpu_renderer.rs`.

`[patch.crates-io]` in Quire's `Cargo.toml` puts it in place of the released one. It has to go up in version together
with GPUI, and can go once GPUI does this itself.
