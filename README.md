# Breakday contract

[![CI](https://github.com/UseBreakday/breakday-contract/actions/workflows/ci.yml/badge.svg)](https://github.com/UseBreakday/breakday-contract/actions/workflows/ci.yml)
![Rust 1.97](https://img.shields.io/badge/Rust-1.97-CE422B)
![Soroban SDK 30.1](https://img.shields.io/badge/Soroban%20SDK-30.1-7510F7)
![target wasm32v1](https://img.shields.io/badge/target-wasm32v1--none-654FF0)
![network Testnet](https://img.shields.io/badge/network-Testnet-007ACC)
[![license MIT](https://img.shields.io/badge/license-MIT-70A500)](LICENSE)

The lock behind Breakday. You put USDC in a vault, pick a date, and the vault stays shut until that day. It is a [Soroban](https://developers.stellar.org/docs/build/smart-contracts) contract on Stellar.

> **Testnet only.** No outside security expert has checked this code. Don't use it with real money.

## For judges

**A student can undo a panic withdrawal of tuition money.** The rule is enforced here, in the contract. The app starts every new vault in the [second contract, `contracts/vaults`](contracts/vaults/README.md): see its [code](contracts/vaults/src/lib.rs) and [tests](contracts/vaults/src/test.rs). The address under *On Testnet* below is the first contract. [Proof for each judging criterion and how Breakday differs](https://github.com/UseBreakday/breakday-deploy#for-judges).

## On Testnet

| | |
|---|---|
| Contract | [`CDNW44BQFC3Z2P3C4VS66YCPOQME3M32WVJF7ZFL3LKDFUNAJFGIBGAV`](https://stellar.expert/explorer/testnet/contract/CDNW44BQFC3Z2P3C4VS66YCPOQME3M32WVJF7ZFL3LKDFUNAJFGIBGAV) |
| Token | Circle's test USDC |
| Early wait | 2 days |

Everything an app needs to connect is in [`deployments/testnet.json`](deployments/testnet.json), including the hash of the exact build that is live.

## What it promises

- **Money only goes back to its owner.** `open` pays the address that owns the vault, and no function pays anyone else.
- **Nobody is in charge of it.** There is no admin, no upgrade, no pause and no fee. The token and the early wait are set once, at deployment.
- **It never traps money.** The owner can always ask to open early, wait, and take everything out.
- **A longer wait can't be added.** Asking early never moves the date later.

## How a vault works

```mermaid
stateDiagram-v2
    [*] --> Shut: create
    Shut --> Shut: deposit
    Shut --> Asked: ask_early
    Asked --> Asked: deposit
    Asked --> Shut: cancel_early
    Shut --> Openable: the date comes
    Asked --> Openable: the early wait ends, or the date comes
    Openable --> Closed: open
    Closed --> [*]
```

## Functions

Times are Unix seconds. Amounts are in the token's smallest unit: 1 USDC is `10000000`.

| Function | Who signs | What it does |
|---|---|---|
| `create(owner, name, kind, target, open_at, first_amount) -> u32` | owner | Starts a vault, puts the first money in, returns its id |
| `deposit(owner, id, amount) -> i128` | owner | Adds money to a shut vault, returns the new balance |
| `ask_early(owner, id) -> u64` | owner | Asks to open early, returns when it will open |
| `cancel_early(owner, id)` | owner | Takes that request back |
| `open(owner, id) -> i128` | owner | Sends everything to the owner once the day has come |
| `keep_alive(owner, id)` | nobody | Extends how long the record stays live on the ledger |
| `get(owner, id) -> Vault` | nobody | One vault |
| `list(owner, start, limit) -> Vec<Vault>` | nobody | Up to 20 vaults, oldest first |
| `count(owner) -> u32` | nobody | How many vaults the owner has started |
| `is_open(owner, id) -> bool` | nobody | Whether `open` would work now |
| `token() -> Address` | nobody | The token the vaults hold |
| `early_wait() -> u64` | nobody | Seconds between asking and opening early |

Ids count up from 0 for each owner, so a vault is always named by its owner and id together.

### Limits

| Rule | Value |
|---|---|
| Longest lock | 5 years |
| Early wait | 1 second to 30 days, fixed at deployment (2 days on the public deployment) |
| Name | 1 to 32 bytes |
| Vaults in one `list` call | 20 |

### Errors

| Code | Name | Meaning |
|---|---|---|
| 1 | `VaultNotFound` | No vault has this owner and id |
| 2 | `InvalidAmount` | Amounts must be above zero |
| 3 | `InvalidOpenDate` | The date is in the past or over five years away |
| 4 | `InvalidName` | The name is empty or over 32 bytes |
| 5 | `StillShut` | It can't be opened yet |
| 6 | `AlreadyOpen` | It can be opened now, so this no longer applies |
| 7 | `Closed` | The money has been taken out |
| 8 | `AlreadyAsked` | An early opening is already waiting |
| 9 | `NotAsked` | There is no early opening to cancel |
| 10 | `Overflow` | A number would be too large |
| 11 | `InvalidEarlyWait` | The early wait is outside its limits |

### Events

Every event has `owner` and `id` as topics, after its own name.

| Event | Data |
|---|---|
| `created` | `open_at`, `target` |
| `deposited` | `amount`, `balance` |
| `early_asked` | `early_at` |
| `early_cancelled` | none |
| `opened` | `amount` |

## Know before you use it

- **Everything is public.** Anyone can read a vault's name, amounts and dates on the ledger. Don't put private details in a name.
- **USDC has an issuer.** The issuer of a Stellar asset may be able to freeze a balance. This contract can't prevent that.
- **Records can be archived.** Stellar archives entries nobody touches for a long time. Archived vaults aren't lost: they can be restored, and `keep_alive` stops it happening.
- **There is no way to fix a deployed contract.** With no upgrade function, a new version means a new address. Vaults in the old one keep working by the old rules.

## The second contract

[`contracts/vaults`](contracts/vaults/README.md) adds other kinds of rule, money from other people, and gifts. It is on Testnet too, at [`CCILSO3W3TLQHSCKO23IOR75WZUMI7ALKVVWF55ZIRI7PXABMOZHVT5G`](https://stellar.expert/explorer/testnet/contract/CCILSO3W3TLQHSCKO23IOR75WZUMI7ALKVVWF55ZIRI7PXABMOZHVT5G). The app starts every new vault there. Vaults already in the first contract stay in it.

## Build and test

You need [Rust](https://rustup.rs) and [Stellar CLI](https://developers.stellar.org/docs/tools/cli) 30 or newer. The right Rust version installs itself from `rust-toolchain.toml`.

```bash
cargo test
stellar contract build
```

The tests cover every rule above, every kind of signature that should be refused, and thousands of random actions checked against a simple model of the money.

## The other parts

- [breakday-frontend](https://github.com/UseBreakday/breakday-frontend): the web app
- [breakday-backend](https://github.com/UseBreakday/breakday-backend): messages, reminders and history
- [breakday-deploy](https://github.com/UseBreakday/breakday-deploy): setup and end-to-end tests

## Contributing

Read [CONTRIBUTING.md](CONTRIBUTING.md) first. Found a way to break the lock? Follow [SECURITY.md](SECURITY.md) and don't open a public issue.

## Design

Breakday's UI was designed by [DesignByDami](https://github.com/DesignByDami).

## Research and testing

Research and testing by [zbpchocolate-ship-it](https://github.com/zbpchocolate-ship-it).

## Licence

[MIT](LICENSE)
