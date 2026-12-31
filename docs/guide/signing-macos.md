# Signing for macOS

macOS blocks a program that somebody downloads with a browser, unless its developer
signed it and Apple checked it. Apple calls that check notarization.
`communique release sign` does both for programs that are already packed in
`.tar.gz` archives.

It is made for a job of its own. The job that builds then never sees Apple's keys,
and neither do the build scripts of your dependencies.

It works for programs in any language, and without the rest of communiqué. It never
calls a model.

## In GitHub Actions

```yaml
  sign:
    needs: build
    runs-on: macos-latest
    timeout-minutes: 60
    permissions:
      contents: read
    outputs:
      files: ${{ steps.sign.outputs.files }}
    steps:
      - uses: actions/download-artifact@v8
        with:
          name: unsigned-macos
          path: dist
      - uses: jdx/communique/release-sign@<version>
        id: sign
        with:
          archives: dist/*.tar.gz
          bins: mytool
          identity: "Developer ID Application: Your Name (TEAMID)"
          identifier: com.example.{{ bin_name }}
          certificate: ${{ secrets.APPLE_CERTIFICATE }}
          certificate-password: ${{ secrets.APPLE_CERTIFICATE_PASSWORD }}
          notary-key: ${{ secrets.APPLE_NOTARY_KEY }}
          notary-key-id: ${{ secrets.APPLE_NOTARY_KEY_ID }}
          notary-issuer: ${{ secrets.APPLE_NOTARY_ISSUER }}
      - uses: actions/upload-artifact@v7
        with:
          name: signed-macos
          path: dist/*.tar.gz
          if-no-files-found: error
```

The build job uploads its archives as `unsigned-macos`, and the job that publishes
takes `signed-macos`. Make checksum files after signing, because signing changes
the archives.

Put the secrets into an [environment](https://docs.github.com/actions/deployment/targeting-different-environments/using-environments-for-deployment)
that only your release branches or tags may use, and name it in this job. Every
workflow on any branch can read a repository secret.

| Input | Description |
|-------|-------------|
| `archives` | `.tar.gz` or `.tgz` files, one path or glob per line. They are replaced. Required |
| `bins` | Programs to sign, one per line. Every archive must have all of them. Required |
| `identity` | Full name of the certificate, or its SHA-1 fingerprint if two have the same name. Required |
| `identifier` | Name inside the signature. `{{ bin_name }}` stands for the name of the program. Required |
| `entitlements` | A plist file with [entitlements](https://developer.apple.com/documentation/bundleresources/entitlements), if the program needs any. Check out your repository first |
| `notarize` | `false` leaves out Apple's check |
| `timeout` | How long to wait for Apple, such as `45m`. The default is `30m`. Give the job more time than that |
| `certificate`, `certificate-password` | The certificate with its key. Required |
| `notary-key`, `notary-key-id`, `notary-issuer` | The key for Apple's check. Required unless `notarize` is `false` |
| `version` | Exact communiqué version. The default is the version of the action |

| Output | Description |
|--------|-------------|
| `files` | The signed archives as `sha256sum` prints them, one `checksum  file name` per line |
| `submission` | Apple's number for the check |
| `result` | Everything that was signed, as JSON |

A runner with Apple silicon is needed. It also signs programs for Intel Macs and
universal ones.

## Apple's keys

You need a paid membership in Apple's developer program.

- **Certificate:** create one of the type "Developer ID Application". In Keychain
  Access, export it together with its key and Apple's intermediate certificate as a
  `.p12` file with a password. The secret is that file as base64:
  `base64 -i certificate.p12`.
- **Notary key:** create a team key under "Users and Access" → "Integrations" in App
  Store Connect. It is a `.p8` file, and the secret can be its text or base64. The
  page also shows the key ID and the issuer ID. An individual key doesn't work here,
  because it has no issuer ID.

**A missing key is an error.** The command never leaves out a step because a secret
is empty.

## On your own Mac

```sh
export APPLE_CERTIFICATE="$(base64 -i certificate.p12)"
export APPLE_CERTIFICATE_PASSWORD=...
export APPLE_NOTARY_KEY="$(cat AuthKey.p8)"
export APPLE_NOTARY_KEY_ID=...
export APPLE_NOTARY_ISSUER=...

communique release sign dist/mytool-macos.tar.gz \
  --bin mytool \
  --identity "Developer ID Application: Your Name (TEAMID)" \
  --identifier "com.example.{{ bin_name }}"
```

`--no-notarize` only signs. `--json` prints what was signed.

## What it does

1. It takes the named programs out of the archives. A name such as `mytool` is found
   in any folder. If there are several files with that name, use the path in the
   archive, such as `bin/mytool`, or `./mytool` for one that is in no folder.
2. It signs each with `codesign`, the hardened runtime and a timestamp from Apple.
   Then it reads the signature back and compares name, runtime, timestamp and
   entitlements.
3. It puts the signed programs into new archives, and checks these programs with
   `codesign --verify`.
4. It sends all programs to Apple in one request and waits.
5. Only when Apple accepts them does it replace your archives.

**If anything fails, your archives stay as they were.** That includes a program that
is missing or isn't a macOS program. If Apple rejects a program, the message has
Apple's reasons.

**Nothing else in an archive changes.** Only the contents of the programs are
exchanged. Order, owners, times, links and attributes of all files stay the same,
and the command compares both archives before it goes on. Packing always gives the
same file for the same content. Two runs still differ, because each signature has
its own timestamp.

**What happens to the keys:**

- The certificate goes into a keychain that only exists for this run, with a random
  password. It is deleted before the wait for Apple starts, and also after an error
  or when the job is canceled. Your login keychain isn't used.
- Passwords are never arguments of another program, because other programs could read
  those. The key ID and the issuer ID are, since `notarytool` takes them no other
  way. They are names, not secrets.
- The certificate and the notary key are files only while Apple's tools read them,
  in a folder that only your user can open.

## Limits

- Only `.tar.gz` and `.tgz`. No `.zip`, `.tar.xz`, `.dmg`, `.pkg` or app bundles.
- Apple's approval isn't attached to the program. That only works for apps, disk
  images and installers. macOS asks Apple instead when somebody opens the program for
  the first time, so that needs a connection.
- Other macOS programs and libraries in an archive stay as they are, with a warning.
