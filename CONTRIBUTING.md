# Contributing

Small, reproducible changes are easiest to review. Describe the musical use case and include a synthetic reproduction when possible. For an architectural change, open an issue before committing to an implementation.

1. Fork the repository and create a focused branch. Follow [the build guide](docs/building.md).
2. Keep project mutations in Rust. Share command validation between the CLI and the desktop. Use stable IDs and preserve candidate scope, undo and save/reopen behavior.
3. Check local operation with model listening disabled. If the change affects audio, include sample rate, signal flow and a measurable expectation.
4. Run relevant tests, document what you skipped and check the diff for private files. Update public protocol examples when behavior changes.
5. Send a pull request with attribution for any third-party work. Only submit code, media and documentation you can share under their stated terms.

Original contributions are accepted under AGPL-3.0-only. Contributors retain their copyright. Submitting a pull request does not grant a separate proprietary relicensing right.

Use the [security channel](SECURITY.md) for vulnerabilities and follow the [community guidelines](CODE_OF_CONDUCT.md).
