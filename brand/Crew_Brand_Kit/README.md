# Crew brand kit

Crew is a voice-first app for managing personal AI agents. The default logo and app icons use the color 3D Huddle. The approved pose is the tall rounded huddle with all three faces oriented inward and forward. The wordmark uses a tightly spaced Avenir Next Demi Bold treatment, supplied as outlines with no font installation required.

## Where to start

| Need | Use |
| --- | --- |
| Full-size light or dark app artwork | `masters/` |
| Alternate full-size app icons | `alternates/app-icons/` has 2D color plus black-on-white and grayscale-on-charcoal versions. |
| Wordmark only | `brand/wordmark/` |
| Logo beside or above the Crew wordmark | `brand/lockups/` |
| Plush huddle with no background | `brand/mascot/crew-huddle-plush.png` |
| Flat or one-color artwork | The SVG and PNG versions in `brand/mascot/` |
| Website header or in-app branding | A horizontal lockup. Use the light version on pale surfaces and the dark version on deep surfaces. |
| Small UI mark, favicon, or one-color use | Use the flat art. The browser favicon already uses this treatment. |

The plush art and plush lockups are transparent PNGs and are the primary brand treatment. The flat color, solid ink, reverse white, and three-tone gray marks use the same pose. The flat art, flat lockups, and wordmark SVGs are vector. Keep the agents in raspberry, marigold, blue order. Use the light-background wordmark on pale surfaces and the dark-background wordmark on deep surfaces.

## Palette

| Role | Color |
| --- | --- |
| Raspberry | `#E62E78` |
| Marigold | `#FFBA22` |
| Blue | `#007DDF` |
| Cream | `#F8F1E6` |
| Graphite | `#17181D` |
| Ink | `#18171B` |

The first three values are the flat logo colors. Felt artwork contains tonal variation.

## Platform handoff

- **iOS and iPadOS.** Copy `apple/iOS/AppIcon.appiconset` into your Xcode asset catalog or move its three 1024px PNGs into the Any, Dark, and Tinted wells of the existing AppIcon set. The color artwork is full square so the system can apply its mask.
- **Apple Icon Composer.** `apple/Icon-Composer/` includes a centered transparent foreground and the two background colors for building a layered project in Icon Composer.
- **macOS.** `apple/macOS/Crew.icns` contains native icon representations. The editable source PNG sizes are in `Crew.iconset`.
- **Android.** Merge the contents of `android/res/` into your app's `res/` directory. Set `android:icon="@mipmap/ic_launcher"` and, if used, `android:roundIcon="@mipmap/ic_launcher_round"` on the application element. The folder includes legacy, adaptive, and monochrome themed resources. The separate Google Play listing PNG is in `android/google-play/`.
- **Windows.** Use `windows/Crew.ico` for the app or installer icon. Separate PNG sizes are included.
- **Web and PWA.** Copy the favicons and Apple touch icon from `web/`. The head snippet assumes they are served at your site root. Merge the example manifest's icons array into your own manifest and adjust paths to match where you deploy the PNGs. Standard light and dark PNGs are included. The sample manifest picks dark as its default and includes separately padded maskable icons.
- **Social.** `social/` includes matching 512px avatar and 1200 × 630 share card artwork in both appearances.

## Platform references

- [Apple app icon asset catalog](https://developer.apple.com/documentation/xcode/configuring-your-app-icon)
- [Apple Icon Composer](https://developer.apple.com/documentation/xcode/creating-your-app-icon-using-icon-composer)
- [Android adaptive icons](https://developer.android.com/develop/ui/compose/system/icon_design_adaptive)
- [Google Play icon specifications](https://developer.android.com/distribute/google-play/resources/icon-design-specifications)
- [MDN PWA icons](https://developer.mozilla.org/en-US/docs/Web/Progressive_web_apps/How_to/Define_app_icons)
