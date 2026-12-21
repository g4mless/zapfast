# Packaging

This fork packages ZapFast for Windows only: a portable zip and a per-user MSI
for x64 and arm64, built by `release.yml` on a `v*` tag.
[`native-packages.yaml`](native-packages.yaml) pins the shared CLI and declares
the two Windows targets; their recipes stay in `packaging/windows/`.

```sh
gem install native-packages --version 0.11.0
native-packages validate
native-packages build --version 1.2.3 --target windows-amd64 --defer-recipes --output dist/windows-packages
```

`build` reads its input from `dist/windows-input-x86_64-pc-windows-msvc` (or
`...-aarch64-...` for `windows-arm64`): `zapfast.exe`, `README.md`, `LICENSE`,
`THIRD-PARTY-NOTICES.md` and `packaging/windows/zapfast-installer.txt`, as the
release job copies them. `packaging.yml` installs, updates and removes the MSI
on every change to its packaging.

To try a branch without a release, run the Build workflow (Actions > Build >
Run workflow): it uploads an unsigned release build of `zapfast.exe` as an
artifact, for x64 and, when asked, arm64.

To upgrade the tool, change `tool.version` in `native-packages.yaml` and every
`gem install native-packages` pin in the workflows together.

## Windows installer

Windows releases ship the portable zip and a per-user Windows Installer
package, `zapfast-vX.Y.Z-<target>.msi`, built by native-packages from
`packaging/windows/zapfast.wxs` (`packaging/windows/msi.rb`). Releases up to
0.20.1 also shipped an Inno Setup program (`-setup.exe`); it is gone, because
the package is the one winget's manifests install, and the one signed and tested.

The package takes over a copy the Inno Setup program installed: it installs
into that folder, removes Inno's uninstaller and its Settings > Apps entry, and
leaves the user's data (session, archive, settings) alone, as they live
outside the program folder. ZapFast 0.20.0 and later update to the package by
themselves (the updater prefers the `.msi`). Older versions look for a
`-setup.exe` that new releases no longer have, so they stop finding updates;
their users download the `.msi` once (`docs/_guide/download.md` says so).
`packaging/windows/zapfast.iss` stays only so `test-installer.ps1` can make an
Inno install for the package to take over.

The package also registers the `whatsapp:` link scheme for the user, under
`HKCU\Software\Classes`, as `zapfast.desktop` declares it on Linux: a link
runs `zapfast.exe` with the link. When another program already registered
`whatsapp:`, with a `whatsapp\shell\open\command` or a default verb of its
own under `whatsapp\shell`, for the user or the whole machine, the package
leaves the links to it; a registration that is exactly the command the
replaced install wrote is renewed. Windows Installer removes these values by
name on uninstall and when an update replaces the package, so a program that
registered `whatsapp:` after ZapFast loses its registration then. `wa:`, which
`zapfast.desktop` also declares, is left out because ZapFast does not read
`wa:` links.

## Windows signing

Tag releases sign `zapfast.exe` and the MSI with Azure Artifact Signing, as
**PlentyLabs UG (haftungsbeschränkt) & Co. KG**, through native-packages:
`windows.signing` in `native-packages.yaml` turns it on,
`native-packages sign-windows` signs `zapfast.exe` before the zip and the MSI
pack it, and `native-packages build` signs the MSI before recording its
checksum. Each
signature is SHA-256 Authenticode with Microsoft's RFC 3161 timestamp, checked
to be `Valid` and PlentyLabs' before anything is attested or uploaded (see
native-packages'
[Windows code signing](https://github.com/crmne/native-packages/blob/v0.14.1/docs/_guides/windows-signing.md)).
The account, `plentylabs` in West Europe,
is shared by Carmine's Windows apps and managed in `crmne/terraform`
(`azure/signing.tf`, its README's "Code signing").

No secret is involved. The Windows build jobs run in this repository's
`windows-signing` environment, which deploys only from `v*` tags, and sign in
through GitHub's OIDC token as the Entra app `GitHub zapfast Windows signing`.
That app trusts only `repo:crmne@106617/zapfast@1350713137:environment:windows-signing` (GitHub's immutable subject, with the owner's and repository's ids) and holds
the "Artifact Signing Certificate Profile Signer" role on the account. The
environment's variables, none of them secret, are `AZURE_CLIENT_ID`,
`AZURE_TENANT_ID`, `AZURE_SUBSCRIPTION_ID`, `AZURE_SIGNING_ENDPOINT`,
`AZURE_SIGNING_ACCOUNT` and `AZURE_SIGNING_PROFILE`.

`AZURE_SIGNING_PROFILE` names the Public Trust certificate profile
`plentylabs`, created once PlentyLabs' identity validation completed
(2026-10-26), so every tag release signs. Without the environment's signing
variables releases build unsigned; with only some of them, the Windows build
fails rather than ship unsigned.

A signature doesn't silence SmartScreen at once: reputation builds as people
download releases signed by the same publisher, so keep signing every release
with this identity.

## winget

`packaging/winget/` holds the manifests for the `crmne.ZapFast` package in
[microsoft/winget-pkgs](https://github.com/microsoft/winget-pkgs). They install
the per-user MSI of each stable release, which also takes over a copy installed
by the Inno Setup installer; its fixed UpgradeCode tells winget which installed
program is ZapFast. v0.19.0 and earlier ship no MSI, so the first winget
version is the first release that does.

Submission is a manual step for the maintainer, after the release's assets and
`checksums.txt` exist. Nothing in CI submits it. Write the manifests from the
published release, then validate and submit them from a fork of winget-pkgs:

```sh
python3 packaging/winget/manifests.py vX.Y.Z /path/to/winget-pkgs
winget validate --manifest /path/to/winget-pkgs/manifests/c/crmne/ZapFast/X.Y.Z
winget install --manifest /path/to/winget-pkgs/manifests/c/crmne/ZapFast/X.Y.Z
```

Commit only that version's directory and open a pull request to
`microsoft/winget-pkgs` (or use `wingetcreate submit` on the directory). Its
validation installs the package and records anything else it needs. Later
releases can reuse the same command or `wingetcreate update crmne.ZapFast`;
change the templates here when the description or installers change, so the
next submission keeps them.
