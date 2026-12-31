# Automatic saving

A small contract that moves a set amount into your own vault in the [second contract](../vaults/README.md), on a schedule you approve. The vault contracts are not changed.

> **Testnet only.** No outside security expert has checked this code.

On Testnet at [`CBT7JZG6AXBDF6BBWMJ2JVNA676IU4C6ERDCTZCVBLLLP2F77D4B2JTE`](https://stellar.expert/explorer/testnet/contract/CBT7JZG6AXBDF6BBWMJ2JVNA676IU4C6ERDCTZCVBLLLP2F77D4B2JTE). Details are in [`deployments/testnet-autosave.json`](../../deployments/testnet-autosave.json).

## What it promises

- You approve exactly the total: the amount times the number of savings.
- Money only goes from you into your own vault, at most once per period (at least a day), for at most 180 days.
- Missed days are not caught up.
- Nothing moves once the vault's date comes, while an early opening is waiting, or if you turn money from others off.
- No admin, no upgrade, no pause and no fee.

The vault has to accept money from others (`set_accepting`), because the saving arrives as a contribution. While that is on, anyone who knows the vault can add money to it too.

## Functions

| Function | Who signs | What it does |
|---|---|---|
| `start(owner, id, amount, every, times, approve_until)` | owner | Starts or replaces a saving |
| `stop(owner, id, approve_until)` | owner | Stops it and takes the approval back |
| `run(owner, id) -> i128` | nobody | Makes the saving that is due |
| `get(owner, id)` | nobody | Reads it |

Errors: 1 `NoAutoSave`, 2 `TooSoon`, 3 `BadSchedule`, 4 `TooSmall`, 5 `Overflow`. A refusal by the vault shows the vault contract's own error.
