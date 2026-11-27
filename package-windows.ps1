# Build the release MSI using the active Windows Rust toolchain and WiX 5.
$ErrorActionPreference = 'Stop'
Push-Location $PSScriptRoot
try {
    if (-not (Get-Command wix -CommandType Application -ErrorAction SilentlyContinue)) {
        throw 'Install WiX with: dotnet tool install --global wix --version 5.0.2'
    }

    $compiler = rustc -vV
    if ($LASTEXITCODE -ne 0) { throw 'Could not query the Rust toolchain.' }
    $target = ($compiler -match '^host: ') -replace '^host: ', ''
    $architecture = switch -Regex ($target) {
        '^x86_64-pc-windows-msvc$'  { 'x64' }
        '^aarch64-pc-windows-msvc$' { 'arm64' }
        '^i686-pc-windows-msvc$'    { 'x86' }
        default { throw "Unsupported Rust host: $target. Use a Windows MSVC toolchain." }
    }

    $package = cargo pkgid --locked
    if ($LASTEXITCODE -ne 0) { throw 'Could not determine the Cargo package version.' }
    $version = ($package -split '[#@]')[-1]
    # Link the MSVC runtime into the packaged binary for machines without the redistributable.
    cargo rustc --release --locked --bin thumbnail-viewer --target $target --target-dir target -- -C target-feature=+crt-static
    if ($LASTEXITCODE -ne 0) { throw 'Release build failed.' }

    $exe = (Resolve-Path "target/$target/release/thumbnail-viewer.exe").Path
    $output = "target/packages/Thumbs-$version-windows-$architecture.msi"
    New-Item -ItemType Directory -Force target/packages | Out-Null
    wix build packaging/windows.wxs -arch $architecture -d "AppVersion=$version" -d "AppExe=$exe" -pdbtype none -out $output
    if ($LASTEXITCODE -ne 0) { throw 'Could not build the MSI.' }
    Write-Host "Built $((Resolve-Path $output).Path)"
} finally {
    Pop-Location
}
