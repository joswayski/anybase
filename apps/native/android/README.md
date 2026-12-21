# Anybase for Android

Native Kotlin/Jetpack Compose database client backed in-process by Anybase's Rust bridge. There is no WebView, local server, account, telemetry, or cloud sync. Profiles and query history use the app-private `dbm-mobile.sqlite3`; credentials exist only in bridge memory and are discarded on disconnect/background/session disposal.

## Requirements and build

- JDK 17, Android SDK/build tools 36
- NDK `27.2.12479018`, CMake 3.22.1
- Rust Android targets, and `cargo-ndk` on `PATH`

```bash
apps/native/android/build.sh
# Instrumented native Compose/JNI demo checks (connected Android device/runner).
# They also save screenshots under app/build/outputs/connected_android_test_additional_output.
apps/native/android/gradlew -p apps/native/android connectedDebugAndroidTest
```

`build.sh` invokes `cargo ndk` twice, producing the `arm64-v8a` and `x86_64` Rust archives before it starts Gradle. CMake then statically links the prebuilt archive into `libdbm_android.so`; Gradle does not invoke Cargo. Re-run the script after Rust/core changes. The wrapper is pinned to Gradle 8.13 with checksum validation; AGP is 8.13.0, Kotlin 2.2.20, and the Compose BOM is 2025.09.01.

Each connection has a Read-only switch (off for new connections; it blocks edits and writes, and the core enforces it) and a TLS mode: Required (the default), Preferred or Disabled. Importing a URL keeps its TLS setting. Required and Preferred verify certificates: the app exports Android's `TrustManagerFactory` accepted issuers to an app-private PEM bundle and passes its absolute path as `caCertPath`; it never disables certificate validation. Disabled sends everything unencrypted, password included, so keep it to a VPN or a network you trust. SSH tunnels and the desktop updater are not available on phones.

Editing follows the macOS app and uses the same bridge commands:

- **Query tab:** Run executes the statement under the cursor, or the selection (`executionTarget`), and asks first when `requiresConfirmation` says a statement may change or remove many rows. Results are capped at the desktop's 10,000 rows. History lists the connection's recent statements for the current database; tap one to load it into the editor.
- **Table and key tabs:** 200 rows per page (Filters sets fewer), filters, sort (tap a header) and Refresh. On writable connections with a primary key, tap a cell to edit it (`editableText`, then `parseCell`), tap row numbers to select rows and delete them, and Add row on PostgreSQL and MySQL tables. Staged edits are amber, deletes red and new rows green. Review lists every change with the changed characters marked (`inlineDiff`); Apply sends them in one `applyTableMutations` batch. Rows another writer changed since they loaded come back as conflicts, and the page reloads with their current values. Read-only connections show no edit controls.
- **CSV:** Export CSV writes every row matching the filters and sort to the app cache (`exportCsv`; only the newest export is kept) and opens the share sheet through a `FileProvider`. Copy CSV puts the selected rows on the clipboard, marked sensitive (`csv`).

Moving Anybase to the background, including switching to the app you share a CSV with, immediately invalidates and clears query, result, staged-change and password UI state, then queues session disposal behind any active bridge call; it does not cancel server work. Return to the app to start a fresh local bridge session. Normal app screenshots are blocked; only the debug demo allows them. For safe private-endpoint access, limits, and lifecycle details, see [`docs/mobile.md`](../../../docs/mobile.md).

The fixture/demo bridge is only reachable with the explicit `demo` activity extra in a debug build, as used by instrumentation. Release builds require the four `DBM_ANDROID_KEYSTORE`, `DBM_ANDROID_KEYSTORE_PASSWORD`, `DBM_ANDROID_KEY_ALIAS`, and `DBM_ANDROID_KEY_PASSWORD` variables. Set `DBM_BUILD_NUMBER` to a positive, increasing version code and run `bash apps/native/android/build.sh assembleRelease bundleRelease`. The signed APK and AAB are under `app/build/outputs/apk/release` and `app/build/outputs/bundle/release`. CI uses the same AWS upload key as Caper; the [mobile release setup](../../../docs/mobile.md#signed-mobile-releases-capers-distribution-path) covers downloads and optional Play internal delivery.

Paper Mono is bundled under the SIL Open Font License 1.1 for UI, SQL, and data. Regular and bold font files live in `app/src/main/res/font` (it has no italic faces; Android slants the regular one when italics are asked for); the notice is packaged from `app/src/main/assets`.
