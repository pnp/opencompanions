# Windows Work IQ file-search preview

This local test window demonstrates the Mac Files JSON output contract.
It is not a shipping companion.
Python and Tk are test tools. They are not bundled with the Rust apps.
The Files executable, Graph client, caches and releases stay unchanged.
Spec: #148. Production source selection remains separate in #114.

## Build and open

Run these commands from the repository root:

```powershell
cargo build --locked --release --manifest-path tools\companion-auth\Cargo.toml --features workiq-probe --bin workiq_probe --target x86_64-pc-windows-msvc --target-dir target\workiq-preview
python tools\files-workiq-preview\preview.py
```

Check **Enable Work IQ search**.
Enter a question.
Press Return or select **Search Work IQ**.
The existing native helper performs silent WAM sign-in and one Work IQ request.
The explicitly selected client defaults to the existing Ask Work IQ client.
Use `--client-id <GUID>` to select another authorized client.
This does not change the Graph client or grant consent.

The output prefix matches Mac Files.
It requests at most eight documents with `title`, `url` and `reason`.
The preview rejects malformed schemas and deduplicates exact original URLs.
The Rust helper checks links with the shared SharePoint URL policy.
Invalid links are omitted.
Select a row and choose **Open selected file** to use the default browser.
Returned reasons are not independently verified citations.

The toggle starts off. Typing does not submit.
Turning it off clears results and stops the local wait.
Stop and close terminate only the test-owned helper process.
Remote work may still complete and consume credits.
There is no automatic retry, Graph fallback, result mixing or persistent cache.
The UI does not independently compare its WAM account to an active Files window.
Production integration must add that account comparison.

For one explicitly authorized submission on opening, pipe a question:

```powershell
'Which documents describe the handover?' | python tools\files-workiq-preview\preview.py --run-once
```

This submits once and keeps the window open.
Do not repeat an uncertain request.
No live answers or private titles are written to logs.
Console output reports only completion, file count and elapsed time.

## Synthetic checks

Build the diagnostic first.
These tests send no Work IQ questions:

```powershell
python -m unittest discover -s tools\files-workiq-preview -p test_preview.py -v
cargo test --locked --manifest-path tools\companion-auth\Cargo.toml --features workiq-probe --bin workiq_probe --lib --target x86_64-pc-windows-msvc --target-dir target\workiq-preview
```

The window tests need an interactive Windows desktop.
They cover checkbox keyboard use, explicit submission, stale-result rejection and rendered rows.
This preview does not prove production accessibility, high-contrast or DPI behavior.
