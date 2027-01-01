# Releases

Every release is signed with a key that was never on GitHub. Bunker installs an update only if that signature is good, so somebody who got into the repository could not push one to everybody.

## What is signed

`SHA256SUMS` holds the version on its first line, then the checksum of each package. `SHA256SUMS.sig` is its signature, made with `ssh-keygen`. Before it installs anything, Bunker checks that:

1. the key in `packaging/update/signers` made the signature
2. the signed version is the one it asked for, and newer than the one that is installed
3. the package has the signed checksum

The Arch, Debian and Fedora packages do this as root, in `packaging/update/update`, on the file they then install. The Flatpak does it in the app, before the software app opens the file. If anything is missing or wrong, nothing is installed.

1.0.0 is older than this. It checks the checksums but no signature, so the first signed release has to be installed by hand.

## Make a release

1. Merge a pull request with the new version: `Cargo.toml`, `Cargo.lock`, `packaging/arch/PKGBUILD`, the `<release>` of `data/*.metainfo.xml`, and `packaging/release.md`, which is the release page. Keep that one short: what changed, and anything people have to do. The README has the rest.
2. Run **Actions > Package** on `main` with **Draft a release** ticked.
3. Look over what was merged since the last release. Then download `SHA256SUMS` from the draft, and check that it is the one the Package run made from the commit you mean to release:

   ```bash
   gh attestation verify SHA256SUMS --repo n4g3sy/bunker \
     --signer-workflow n4g3sy/bunker/.github/workflows/package.yml \
     --source-ref refs/heads/main \
     --source-digest <the full commit>
   ```

   If this fails, do not sign: somebody may have changed the draft.

4. Sign it on the computer that has the key:

   ```bash
   ssh-keygen -Y sign -n bunker-release -f ~/.ssh/bunker-release SHA256SUMS
   ```

5. Add the `SHA256SUMS.sig` it makes to the draft, then publish it.
6. Point the downloads of the README at the new version.

A release published without its signature installs nowhere from inside the app.

## Check a download yourself

With `packaging/update/signers`, `SHA256SUMS`, `SHA256SUMS.sig` and the package in the same folder:

```bash
ssh-keygen -Y verify -f signers -I bunker -n bunker-release -s SHA256SUMS.sig < SHA256SUMS
sha256sum --check --ignore-missing SHA256SUMS
```

## Change the key

Add the new key as another line of `packaging/update/signers`, in a release that the old key signs. Remove the old line in a later one. If the old key is lost, everybody has to install the next release by hand.
