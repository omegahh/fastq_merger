# FASTQ Merger

Open `fastq_merger.exe` on 64-bit Windows 10 or 11. The executable runs on its own and processes files locally.

1. Click **Add files** or press **Ctrl+O**. You can also drop files onto the window or the executable.
2. Select at least two files, either all plain (`.fq`, `.fastq`) or all gzip (`.fq.gz`, `.fastq.gz`). A mixed selection leaves the current list unchanged.
3. Use the arrows to change the order. The app reads from top to bottom and skips repeated selections of the same path.
4. Check **Output file**. The suggested file is beside the first input. Use **Browse** to choose a new name or location. The output must use the same compression as the inputs.
5. Click **Merge files**. Wait for the completion message before moving the output. You can cancel while the merge is running.

## How the merge works

The app copies files in order, one chunk at a time. It does no record validation, deduplication or paired-end alignment.

- **Plain FASTQ** files keep their original line endings. The app inserts a newline between nonempty files if the preceding file lacks one.
- **Gzip FASTQ** files are copied byte for byte without decompression or recompression. Each original gzip member keeps its compression level and header. The output size equals the sum of the input sizes. A reader such as `gzip -dc` reads every member, while some readers stop after the first.

For gzip inputs, make sure each FASTQ ends with a newline when decompressed. The app checks the start of each gzip file but cannot repair missing line breaks or verify compressed data and checksums. You can check gzip integrity with `gzip -t merged.fastq.gz`.

Existing files are never overwritten. The app writes to a temporary file in the destination folder and moves it into place after a successful merge. Errors and cancellations discard the temporary file.

## Windows graphics compatibility

If you see `egui_glow requires OpenGL 2.0+`, replace the old executable with version 1.0.1 or later. The Windows build uses Vulkan or Direct3D 12 through `wgpu` and no longer requires OpenGL. Direct3D 12 can use Microsoft's WARP software renderer when a compatible GPU is unavailable.

If a Vulkan driver causes startup problems, you can try Direct3D 12 for the current PowerShell session.

```powershell
$env:WGPU_BACKEND = "dx12"
.\fastq_merger.exe
```

## Build from source

With Rust 1.95 or newer and the Visual Studio C++ build tools installed, run the following in PowerShell from the project root.

```powershell
cargo test --locked
cargo build --release --locked
.\target\release\fastq_merger.exe
```

To include the Explorer icon when building with MSVC, use a Visual Studio Developer PowerShell with the Windows SDK and run these commands after the build.

```powershell
rc.exe /nologo /I assets /fo target\app.res assets\app.rc
cargo rustc --release --locked -- -C link-arg=target\app.res
```

The GUI uses `eframe` and `rfd`. The merger uses `tempfile` for safe output creation. Tests use `flate2` to generate and verify gzip data.

## Windows CI and releases

The [Windows CI workflow](.github/workflows/ci.yml) runs on branch pushes, pull requests, manual runs and version tags. It checks formatting, runs Clippy and the tests, and builds an optimized Windows x64 executable with the Explorer icon. It checks that the app opens with Direct3D 12 before uploading the `fastq_merger-windows-x64` ZIP under **Actions → Windows CI → Artifacts**.

To publish a [GitHub Release](https://github.com/omegahh/fastq_merger/releases), push a tag in the form `vMAJOR.MINOR.PATCH` on the commit you want to release. For example, for version 1.1.0, run

```sh
git tag v1.1.0
git push origin v1.1.0
```

After the Windows build succeeds, the release job publishes `fastq_merger.exe`, `fastq_merger-windows-x64.zip` and `SHA256SUMS.txt`. Only this job has permission to publish. It uses the built-in GitHub Actions token.

## License

FASTQ Merger is available under the [MIT License](LICENSE).
