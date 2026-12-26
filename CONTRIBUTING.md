# Contributing

Thanks for helping. This contract holds people's savings, so small, well-tested changes are best.

1. Pick an open issue, or open one to agree on the idea before you write code.
2. Fork the repo and make a branch.
3. Add a test that fails without your change.
4. Run the same checks as CI:

   ```bash
   cargo fmt --all -- --check
   cargo clippy --all-targets --locked -- -D warnings
   cargo test --locked
   cargo deny --locked check advisories sources bans
   stellar contract build
   ```

5. Open a pull request that says what changed and why.

## What won't be merged

- An admin, an upgrade function, a pause or a fee
- Any way to pay someone other than the vault's owner
- Any way to keep an owner from their money for longer than the rules they agreed to
- Secret keys, seed phrases or `.env` files

If you change a function, an error or an event, update the README in the same pull request. The frontend and backend rely on them.
