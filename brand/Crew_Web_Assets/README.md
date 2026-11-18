# Crew web assets

Crew is for directing your personal AI agents by voice. The color 3D Huddle is the primary mark and app icon. Flat color, black on white, and grayscale on charcoal are alternate treatments of the same approved tall, inward-facing pose.

Open `preview.html` to compare the artwork and switch between light and dark. The preview and its assets work together when extracted.

| Placement | Asset |
| --- | --- |
| Header, navigation, and footer | `assets/brand/crew-horizontal-plush-light.webp` or `crew-horizontal-plush-dark.webp`. The suffix names the background. |
| Compact navigation or workspace avatar | `assets/brand/crew-mark-color.svg`. Ink and white alternatives are included. |
| Wordmark only | `assets/brand/crew-wordmark-ink.svg` or `crew-wordmark-cream.svg`. The text is outlined, so a font download is unnecessary. |
| Vertical placement or one-color use | Stacked plush, flat color, solid monochrome, and three-tone gray lockups in `assets/brand/`. |
| Landing-page or onboarding artwork | Responsive, transparent 400, 800, and 1280px WebP files in `assets/artwork/`. The full-size transparent PNG is included as a fallback or design source. |
| Browser tab, Home Screen, and installed web app | `assets/icons/`, `site.webmanifest`, and `integration/head.html`. |
| Link previews and social profiles | Light and dark 1200 × 630 PNG cards and 512px avatars in `assets/social/`. |
| Voice UI | Five 24px SVGs and an SVG sprite in `assets/voice/`. The optional listening animation respects reduced-motion preferences. |
| Colors | CSS variables and JSON values in `assets/crew-tokens.*`. |

## Integration notes

- Serve `assets/` and `site.webmanifest` at the site root, or adjust paths to fit your project. Update the example social-image URL to your production origin.
- Use the color 3D mark for primary branding. For constrained placements, use the alternate flat mark. Full-color 3D icons are the defaults in the manifest. Optional flat and monochrome app icon sizes are in `assets/icons/alternates/`.
- At 24px and below, use the supplied favicon or use the mark by itself. Keep the smallest usable wordmark size governed by legibility in your layout.
- For CSS-themed voice controls, use the sprite with inline `<svg><use href="/assets/voice/crew-voice-symbols.svg#crew-listening"></use></svg>`. Set the color on the outer SVG. Give the surrounding button or status its own accessible label.
- The theme CSS follows the system setting by default. Set `data-theme="light"` or `data-theme="dark"` on the root element for a manual override. Pair `--crew-text` or `--crew-muted` with `--crew-surface` or `--crew-panel`. The saturated mascot colors are artwork swatches.
