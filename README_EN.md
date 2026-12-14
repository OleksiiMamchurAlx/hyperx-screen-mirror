# Screen-to-keyboard RGB diagnostics and tools

An independent Windows investigation of high CPU usage in NGENUITY Legacy Screen Mirror. The ZIP includes a manual repair procedure and four separate Rust tools for the tested HyperX Alloy Origins keyboard. HyperX, HP, NVIDIA and Microsoft names identify compatibility and the test environment. The project has no vendor affiliation or endorsement.

## Repair in NGENUITY

Open **Keyboard → Lighting**, select **Base Settings**, hide the stale mirror layer and add a new **Screen Mirror** effect. Confirm that the active display is named in the new effect. Rebuilding that binding to the MSI G241 restored the red and blue response in the keyboard preview. After restarting NGENUITY, the repaired base mode recorded 1.64% of total CPU and zero new managed exceptions over 20 seconds. Physical keyboard color was outside this preview test.

## Evidence

The same helper process used 0.41%, 5.29%, and 0.18% of total CPU in an off/on/off comparison. The faulty configuration generated more than 1.3 million managed exceptions in eight seconds. The bounded exception sample retained 4,096 events, all `System.NullReferenceException` (`0x80004003`). The installed effect code dereferences monitor state and retries immediately when compositing throws. The measurements identify the failure mechanism and leave the exact runtime null object unresolved.

The localized report contains [measurements](MEASUREMENTS_RU.md), the [capture and USB path](PATH_RU.md), and the [test plan](TEST_PLAN_RU.md). The chart and its sanitized data are available as `mirror-comparison.png` and `DATA_MIRROR.json`.

The [GPU test receipt](mirror-core/graphics-smoke/COMPOSED_DEFAULT_LIVE_RECEIPT.json) records six runs of the release executable without HID output. The [live test receipt](evidence/RELEASE_LIVE_BINDING.json) ties the separate GPU-to-USB run to the shipped SHA-256. The test checks its deadline before each report. A synchronous Windows HID call already in progress may return after that deadline.

## Tools

- **Background control** inspects the exact NGENUITY Legacy 5.39.0.0 package in the current session. It can close a verified leftover helper after the main app has exited. See the [usage guide](README.md).
- **Mirror core** demonstrates palette throttling and bounded recovery on synthetic frames. It runs without a resident service. See [mirror-core/README_RU.md](mirror-core/README_RU.md).
- **Graphics smoke** tests a generated, process-owned window through Windows Graphics Capture and D3D11. See [graphics-smoke/README_RU.md](mirror-core/graphics-smoke/README_RU.md) for the exact modes and test status.
- **USB output** identifies the pinned `03F0:0591 REV_2122` lighting collection and provides a bounded volatile test. See [usb-output/README_RU.md](mirror-core/usb-output/README_RU.md).

The four Windows executables are unsigned. The release includes a SHA‑256 file for the ZIP and a manifest for the tested binaries. Runtime evidence is specific to the recorded system and hardware revision. Check the test status before using an experimental mode. The source distribution includes third-party notices and the terms for the project's own code.
