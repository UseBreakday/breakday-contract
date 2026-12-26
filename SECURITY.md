# Security

This contract runs on Testnet only and has not been audited.

## Reporting a problem

Please don't open a public issue. Use **Report a vulnerability** on the repo's [Security tab](https://github.com/UseBreakday/breakday-contract/security), and include the steps to repeat it.

Most serious to us are any ways to:

- take money from a vault you don't own
- open a vault before its day
- stop an owner from getting their money
- make balances disagree with what the contract holds

Never send a secret key or seed phrase to anyone, including us.

## The crates we depend on

- `cargo deny` refuses crates reported as malicious or vulnerable, versions their authors took back, and anything that isn't from crates.io. It runs on every change and every day. The rules are in [`deny.toml`](deny.toml).
- `Cargo.lock` holds the fingerprint of every crate, and CI builds with `--locked`.
- Dependabot proposes updates once a release is a week old, and a person merges them.
- Actions are pinned to exact commits.

An update can change the compiled contract. That never changes the ones already on Testnet, because they can't be changed.
