# Release build.

Builds the Rust core and the Avalonia application, then assembles the `dist`
directory consumed by the installer.

```powershell
./scripts/build.ps1
```

The script stops on the first failure. It requires the Rust MSVC toolchain,
the .NET SDK and Inno Setup 6 for the installer step.
