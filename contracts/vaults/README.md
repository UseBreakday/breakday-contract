# The second contract

Vaults with four kinds of rule, money from other people, and gifts. It stands beside the [first contract](../../README.md), which can't be changed. Vaults in the first one stay there, under its rules.

> **Testnet only.** No outside security expert has checked this code. Don't use it with real money.

## On Testnet

| | |
|---|---|
| Contract | [`CCILSO3W3TLQHSCKO23IOR75WZUMI7ALKVVWF55ZIRI7PXABMOZHVT5G`](https://stellar.expert/explorer/testnet/contract/CCILSO3W3TLQHSCKO23IOR75WZUMI7ALKVVWF55ZIRI7PXABMOZHVT5G) |
| Token | Circle's test USDC |
| Early wait | 2 days |
| Least from other people | 1 USDC |

Details, and the hash of the exact build, are in [`deployments/testnet-vaults.json`](../../deployments/testnet-vaults.json).

## What it promises

- **Money in a vault only goes to its owner.** Nobody who added money, and nobody who gave it, can take it out.
- **Money in a gift that hasn't been accepted has two ways out.** Back to the giver, or into a vault owned by the person it is for.
- **The rule can't change.** It is chosen when the vault starts, and so are the date and the emergency share.
- **Nobody is in charge of it.** No admin, no upgrade, no pause and no fee.

The first contract also promises never to trap money. **This one doesn't: a strict vault has no way out before its date, for any reason.** An app must say so before someone starts one.

## The rules

| Rule | Before the date | Longest |
|---|---|---|
| `Flexible` | Any amount, at any time. The date is only a goal | 5 years |
| `Wait` | Everything, after asking and waiting (as in the first contract) | 5 years |
| `Emergency(10, 25 or 50)` | Up to that percentage of what is in the vault then, once and at once. The rest as with `Wait` | 5 years |
| `Strict` | Nothing | 1 year |

Taking less than the emergency share still uses it up. On the date, every vault opens in full.

## Money from other people

- It is off until the owner calls `set_accepting`, and they can turn it off again.
- It belongs to the owner at once and can't be taken back.
- Nobody else can add money while the owner is waiting to open early, or after the date.
- It must be at least the minimum set at deployment.

## Automatic saving

> Not in the contract deployed above. It needs a new deployment.

- The owner picks an amount, how often (at least a day) and how many times (at most 180 days in all), and approves the token allowance for exactly that total.
- After that anyone may call `run_auto` when a saving is due. The money can only go from the owner into their own vault.
- Missed days are not caught up. Nothing moves once the date comes, or while an early opening is waiting.
- `stop_auto` ends it and takes its share of the allowance back.

## Gifts

```mermaid
stateDiagram-v2
    [*] --> Waiting: give
    Waiting --> TakenBack: take_back (giver)
    Waiting --> Accepted: accept (recipient)
    Accepted --> Vault: a vault the recipient owns
```

A gift is `Wait` or `Strict`. It is made for one address, and nothing appears among that person's vaults until they accept. They can accept after the date too, and open it at once.

## Functions

| Function | Who signs | What it does |
|---|---|---|
| `create(owner, plan, first_amount) -> u32` | owner | Starts a vault and returns its id |
| `deposit(owner, id, amount) -> i128` | owner | Adds money |
| `contribute(from, owner, id, amount) -> i128` | from | Adds money to someone else's vault |
| `set_accepting(owner, id, accepting)` | owner | Lets other people add money, or stops them |
| `take(owner, id, amount) -> i128` | owner | Takes part of the money, where the rule allows it |
| `ask_early(owner, id) -> u64` | owner | Asks to open early, returns when it will open |
| `cancel_early(owner, id)` | owner | Takes that request back |
| `open(owner, id) -> i128` | owner | Sends everything to the owner and finishes the vault |
| `give(giver, recipient, plan, amount) -> u32` | giver | Sets a gift aside and returns its id |
| `accept(recipient, giver, gift) -> u32` | recipient | Turns the gift into their vault |
| `take_back(giver, gift) -> i128` | giver | Returns a gift nobody has accepted |
| `start_auto(owner, id, amount, every, times, approve_until)` | owner | Starts automatic saving into a vault |
| `stop_auto(owner, id, approve_until)` | owner | Stops it |
| `run_auto(owner, id) -> i128` | nobody | Makes the saving that is due |
| `get_auto(owner, id)` | nobody | Reads it |
| `keep_alive(owner, id)`, `keep_gift_alive(giver, gift)` | nobody | Extends how long a record stays live |
| `get`, `list`, `count`, `is_open`, `can_take` | nobody | Read vaults |
| `get_gift`, `list_gifts`, `count_gifts` | nobody | Read gifts |
| `token`, `early_wait`, `minimum` | nobody | Read the settings |

A `plan` is `{ name, kind, rule, target, open_at }`. Error codes 1 to 11 mean the same as in the first contract, and 12 to 23 are described in [`src/lib.rs`](src/lib.rs).

## Know before you use it

- **Everything is public**: names, amounts, dates, and the addresses of everyone who gave or added money.
- **A lost wallet is lost money.** Nobody can open a vault without its owner's wallet.
- **The owner's wallet must be able to hold the token.** If it can't, `open` fails and the money stays in the vault until it can.
- The other notes for the [first contract](../../README.md#know-before-you-use-it) hold here too.

## Tests

`cargo test -p breakday-vaults` covers every rule above, every signature that should be refused, and thousands of random actions by three people. After each one it checks who was paid, how much, and that nothing appeared or vanished.
