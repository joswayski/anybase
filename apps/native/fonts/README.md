# Bundled Paper Mono fonts

These are the static Paper Mono TTFs from the
[v1.000 release](https://github.com/paper-design/paper-mono/releases/tag/v1.000)
of [Paper Mono](https://paper.design/mono), licensed under SIL OFL 1.1
(`PaperMono-LICENSE`). Regular (400) and bold (700) serve both UI and code;
medium roles use regular, semibold roles use bold. Paper Mono has no italic
faces, so italic text (`NULL` cells, hints) uses each platform's slanted
regular face. No fonts are fetched at runtime.

Android and iPhone bundle identical copies under `apps/native/android/app/src/main/res/font`
(`paper_mono_*.ttf`) and `apps/native/ios/Resources/Fonts` (`PaperMono-*.ttf`),
with the license at `apps/native/android/app/src/main/assets/PaperMono-LICENSE.txt`
and `apps/native/ios/Resources/PaperMono-LICENSE.txt`. The website bundles the
release's WOFF2 faces and license in `apps/web/src/fonts` instead of using a
font CDN.
