# Windows manager compatibility patch

Fast 0.1.25 keeps pending frame requests across visibility changes and
wakes deferred draws on show or restore. The upstream VSync and teardown
fixes apply alongside the manager's opaque HWND path.
The old local workaround that consumed requests before checking visibility
has been removed. The upstream worker must defer a pending draw before it
can be consumed, including when DWM silently uncloaks the window.

On Windows, COM shutdown can deliver WM_ACTIVATE after Rust has destroyed
the thread's popup state. The native paint and input tests both reproduced
an abort during thread exit. The popup lookup and WM_DESTROY cleanup now
use LocalKey::try_with. A destroyed registry means there are no popups left.
Live window activation and normal popup ownership are unchanged.

For manager 4.3.29, `WindowsPlatform::without_direct_composition` explicitly
selects the existing opaque HWND swap-chain path before any app window opens.
The manager uses it for its opaque main and child windows: GamePP monitoring
was observed to wash out a large region with the premultiplied composition
swap chain; the same signed EXE using the HWND path rendered normally.
The GPU device, D3D11 flip model, Fast drawing, resize/recovery, and first-frame
behavior are unchanged. The default platform constructor and composition
implementation remain intact. No global environment variable or GamePP
setting is changed. This app policy does not support transparent backdrops or
native composition surfaces; revisit it if such a feature is introduced.

Baseline: the published `gpui-fast-windows` **0.1.25** crate from crates.io
(`gpui-fast-windows-0.1.25.crate` SHA-256
`d8c143909bd85d2f78eaec5af72e6cfa4426cd04c3e94bb581c134129336a775`).
The crate's Apache-2.0 `LICENSE`, README and original manifest are retained.
The normalized standalone manifest pins its `gpui-fast` dependency to `=0.1.25`
and sets `publish = false`.

The manager previously applied equivalent compatibility changes to Zed commit
`1d217ee39d381ac101b7cf49d3d22451ac1093fe`. These changes are reapplied to the
published Fast backend without replacing its rendering, composition, device
recovery, scheduling or retained-layer implementations.
For manager 4.3.6 they were rebased from the published 0.1.2 crate onto 0.1.10,
retaining the newer rounded clipping, class names and foreign-message handling.
For the unpublished 4.3.13 candidate they were rebased again onto 0.1.12.
Both draw paths retain the new upstream frame scheduling after the local
first-frame visibility hook; they must not be replaced by the older draw bodies.
The unused upstream `HWND` import in `fast/composition.rs` is also removed.
For manager 4.3.16, `fast/rounded_clip.rs` compiles its shader-path helper and
`PathBuf` import only with `debug_assertions`, matching its sole caller. Release
builds use embedded shaders; this removes an unused-function warning without
changing either rendering path.
The shared `fast/rounded_clip_fixtures.rs` test input is copied from
the matching published `gpui-fast` 0.1.10 crate (Apache-2.0). The Windows pixel
tests refer to that local copy instead of an absent sibling in the upstream
monorepo. It is only compiled with `test-support`, not in a manager release.
One interior 50% green sample accepts both 127 and 128 for Direct3D UNORM
rounding; its other channels, opacity and all clip-edge checks remain exact.

- Fast 0.1.23 owns the initial size, first frame and pending show. The manager
  no longer posts a second first-frame request.
- Resolve GetDpiForWindow, AdjustWindowRectExForDpi and OpenThemeDataForDpi
  dynamically. Older systems fall back to the corresponding legacy APIs.
- `fast/font_loader.rs` and `direct_write.rs`: preserve the earlier Windows 10
  DirectWrite path (`IDWriteFactory3`, `IDWriteFontSetBuilder`, custom
  `IDWriteFontFileLoader`/`IDWriteFontFileStream`). Loader and stream ownership
  keeps supplied font bytes alive. Font files are analyzed and their face
  references added individually instead of using the Windows 10 1703 loader.
  `directx_renderer.rs` obtains rendering parameters from `IDWriteFactory`.
- `fast/color_glyphs.rs`: use the modern `IDWriteFactory4` overload when the
  installed DirectWrite implements it, preserving the baseline format flags.
  Otherwise use the original COLR enumerator. Both variants call `MoveNext`
  before their first `GetCurrentRun`; errors are propagated. Two native-font
  regressions cover capability selection and the forced legacy path.
- The published baseline already uses `GetUserDefaultLocaleName` for its locale,
  but its Jump List code still imports ICU's `u_strlen`. `destination_list.rs`
  replaces that call with a bounded Rust scan of the UTF-16 description buffer,
  preserving the old manager's lack of an external ICU loader dependency.
- `events.rs` / `window.rs`: retire the AccessKit adapter during `WM_DESTROY`
  and programmatic close, while the native handle is still valid. Otherwise
  deferred window cleanup can keep its context alive after HWND destruction;
  UI Automation queries triggered by returning focus to the parent can then
  panic inside AccessKit's coordinate conversion. Live windows retain normal
  accessibility support. Adapter destruction occurs outside the RefCell borrow.

The font-byte lifetime/range tests and hidden-window placement regression are
retained in the compatibility modules. Their execution on a development Windows
machine does not establish older Windows 10, physical mixed-DPI, GPU or game
compatibility. The application build's lockfile and release validation remain
required.

For manager 4.3.19 these changes are rebased onto Fast 0.1.13. The upstream
device-loss/resize recovery, bounded text caches, redundant-frame suppression
and legacy font lookup remain intact. The new `fast/font_fallback.rs` accepts
the retained `IDWriteFactory3`; it uses APIs available on that interface.
`DirectWriteComponents.factory` keeps upstream crate visibility so both font
lookup paths share the same factory. No new minimum Windows version is imposed.
The manager's application-level tests and GUI checks do not simulate actual
device removal or establish older Windows 10/mixed-DPI compatibility.

For manager 4.3.30 these changes are rebased onto Fast 0.1.14. The new upstream
CPU color-glyph bitmap composition and glyph shaping remain intact: only the
DirectWrite factory, font loader and color-enumerator capability adapter are
retained. The text system no longer owns a Direct3D device or receives device
recreation calls; the UI still uses D3D11. The upstream frame-worker wake after
window registration and texture-size guards are retained. The manager continues
to select opaque HWND presentation. No higher Windows requirement is introduced
by these local patches; actual old-Windows validation remains a separate check.

The published native test module writes JSON traces but omits its `serde_json`
dev dependency. Declare it for test builds only, so the upstream Windows
regressions can run; normal manager builds do not gain a runtime dependency.
