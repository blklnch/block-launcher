# Code signing policy

Free code signing provided by [SignPath.io](https://about.signpath.io/), certificate by [SignPath Foundation](https://signpath.org/).

## What is signed

Only the Windows installer (`Block.Launcher_X.Y.Z_x64-setup.exe`) and the program inside it, as built by the
[release workflow](.github/workflows/release.yml) on GitHub-hosted runners, from a tagged commit of this repository.
Nothing built on a personal computer is ever signed. Third-party files are not signed with our certificate.

## Roles

| Role | Who |
|---|---|
| Committers and reviewers | Members of the [blklnch](https://github.com/blklnch) GitHub organization |
| Approvers | Owners of the [blklnch](https://github.com/blklnch) GitHub organization |

Every signing request is approved by hand, after checking that it comes from the release workflow for a tag on `main`.
All members use multi-factor authentication on GitHub and SignPath.

## Privacy

This program does not send any data to the project maintainers. It connects only to:

- Mojang and Microsoft (game files, Java runtime, Microsoft sign-in);
- authlib-injector's download site, once, for a fixed version checked by SHA-256;
- this repository's releases, to look for updates;
- the community the player chose by opening a `blocklauncher://` link: its login server, its configuration file and,
  only if that file names one, its error-report address. Reports never contain passwords or tokens.

See also the [Privacy](README.md#privacy) section of the README.
