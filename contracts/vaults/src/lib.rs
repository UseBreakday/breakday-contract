#![no_std]
//! Breakday vaults, second contract: four kinds of rule, money from other
//! people, and gifts.
//!
//! There is no admin, no upgrade function and no fee. Money in a vault can only
//! ever go to the address that owns the vault. Money in a gift that hasn't been
//! accepted can only go back to the giver, or into a vault owned by the person
//! the gift is for.

use soroban_sdk::{
    contract, contracterror, contractevent, contractimpl, contracttype, panic_with_error, token,
    Address, Env, String, Vec,
};

#[cfg(test)]
mod test;

/// Longest name a vault can have, in bytes. Names are public on the ledger.
pub const MAX_NAME_BYTES: u32 = 32;
/// Longest time a vault can stay shut: five years of 365 days. This also
/// catches a date sent in milliseconds by mistake.
pub const MAX_LOCK_SECONDS: u64 = 5 * 365 * 86_400;
/// Longest time a strict vault can stay shut. It has no way out, so it is
/// shorter.
pub const MAX_STRICT_SECONDS: u64 = 365 * 86_400;
/// Longest wait after asking to open early: 30 days.
pub const MAX_EARLY_WAIT_SECONDS: u64 = 30 * 86_400;
/// Shortest time between two automatic savings: one day.
pub const MIN_AUTO_SECONDS: u64 = 86_400;
/// Longest an automatic saving can run before the owner approves it again. A
/// token approval can't outlive the network's longest entry, about six months.
pub const MAX_AUTO_SECONDS: u64 = 180 * 86_400;
/// Most vaults or gifts returned by one call.
pub const MAX_PAGE: u32 = 20;

/// Codes 1 to 11 mean the same as in the first contract.
#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq, PartialOrd, Ord)]
#[repr(u32)]
pub enum Error {
    /// No vault has this owner and id.
    VaultNotFound = 1,
    /// Amounts must be above zero.
    InvalidAmount = 2,
    /// The date must be in the future and not too far away.
    InvalidOpenDate = 3,
    /// The name is empty or longer than 32 bytes.
    InvalidName = 4,
    /// The vault can't be opened yet.
    StillShut = 5,
    /// The vault can already be opened, so this no longer applies.
    AlreadyOpen = 6,
    /// The money has been taken out and the vault is finished.
    Closed = 7,
    /// An early opening has already been asked for.
    AlreadyAsked = 8,
    /// There is no early opening to cancel.
    NotAsked = 9,
    /// A balance or counter would be too large.
    Overflow = 10,
    /// The early wait must be 1 second to 30 days.
    InvalidEarlyWait = 11,
    /// This vault's rule doesn't allow that.
    NotAllowed = 12,
    /// An emergency share must be 10, 25 or 50, and a gift must be strict or
    /// have a wait.
    InvalidRule = 13,
    /// The emergency share has already been used.
    AlreadyTaken = 14,
    /// That is more than can be taken now.
    TooMuch = 15,
    /// The owner isn't accepting money from other people now.
    NotAccepting = 16,
    /// Money for someone else must be at least the minimum.
    TooSmall = 17,
    /// No gift has this giver and id.
    GiftNotFound = 18,
    /// The gift was already accepted or taken back.
    GiftFinished = 19,
    /// The gift is for someone else, or for the giver.
    WrongPerson = 20,
    /// This vault has no automatic saving.
    NoAutoSave = 21,
    /// The next automatic saving isn't due yet.
    TooSoon = 22,
    /// Save at most once a day, and for at most 180 days in all.
    BadSchedule = 23,
}

/// An amount the owner has approved to move into a vault again and again.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AutoSave {
    pub amount: i128,
    /// Seconds between two savings.
    pub every: u64,
    /// The earliest time of the next one.
    pub next: u64,
    /// How many are left.
    pub left: u32,
}

/// When money may leave a vault before its date. Fixed when the vault starts.
#[contracttype]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum Rule {
    /// Any amount, at any time. The date is only a goal.
    Flexible,
    /// Everything, after asking and waiting.
    Wait,
    /// Up to this percentage, once and at once. The rest as with `Wait`.
    Emergency(u32),
    /// Nothing.
    Strict,
}

/// What someone chooses when a vault starts.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Plan {
    pub name: String,
    /// Which icon an app should show. The contract gives it no meaning.
    pub kind: u32,
    pub rule: Rule,
    /// What the saver hopes to reach. It is a goal, not a rule.
    pub target: i128,
    pub open_at: u64,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Vault {
    pub id: u32,
    pub plan: Plan,
    /// What the vault holds now. Zero once closed.
    pub balance: i128,
    /// What was put in over the life of the vault, by anyone.
    pub total_saved: i128,
    pub created_at: u64,
    /// When it opens early, if the owner has asked.
    pub early_at: Option<u64>,
    /// Whether the emergency share has been used.
    pub share_used: bool,
    /// Whether other people can add money.
    pub accepting: bool,
    /// Who gave it, if it was a gift.
    pub giver: Option<Address>,
    pub closed: bool,
}

#[contracttype]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum GiftState {
    Waiting,
    Accepted,
    TakenBack,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Gift {
    pub id: u32,
    pub recipient: Address,
    pub plan: Plan,
    pub amount: i128,
    pub created_at: u64,
    pub state: GiftState,
}

#[contracttype]
#[derive(Clone)]
enum DataKey {
    Token,
    EarlyWait,
    Minimum,
    Count(Address),
    Vault(Address, u32),
    GiftCount(Address),
    Gift(Address, u32),
    Auto(Address, u32),
}

#[contractevent]
pub struct AutoStarted {
    #[topic]
    pub owner: Address,
    #[topic]
    pub id: u32,
    pub amount: i128,
    pub every: u64,
    pub times: u32,
}

#[contractevent]
pub struct AutoStopped {
    #[topic]
    pub owner: Address,
    #[topic]
    pub id: u32,
}

#[contractevent]
pub struct Created {
    #[topic]
    pub owner: Address,
    #[topic]
    pub id: u32,
    pub rule: Rule,
    pub open_at: u64,
    pub target: i128,
}

#[contractevent]
pub struct Deposited {
    #[topic]
    pub owner: Address,
    #[topic]
    pub id: u32,
    pub amount: i128,
    pub balance: i128,
}

/// Someone else added money.
#[contractevent]
pub struct Contributed {
    #[topic]
    pub owner: Address,
    #[topic]
    pub id: u32,
    pub from: Address,
    pub amount: i128,
    pub balance: i128,
}

/// The owner took some of the money and the vault carries on.
#[contractevent]
pub struct Taken {
    #[topic]
    pub owner: Address,
    #[topic]
    pub id: u32,
    pub amount: i128,
    pub balance: i128,
}

#[contractevent]
pub struct AcceptingSet {
    #[topic]
    pub owner: Address,
    #[topic]
    pub id: u32,
    pub accepting: bool,
}

#[contractevent]
pub struct EarlyAsked {
    #[topic]
    pub owner: Address,
    #[topic]
    pub id: u32,
    pub early_at: u64,
}

#[contractevent]
pub struct EarlyCancelled {
    #[topic]
    pub owner: Address,
    #[topic]
    pub id: u32,
}

#[contractevent]
pub struct Opened {
    #[topic]
    pub owner: Address,
    #[topic]
    pub id: u32,
    pub amount: i128,
}

#[contractevent]
pub struct Given {
    #[topic]
    pub giver: Address,
    #[topic]
    pub gift: u32,
    #[topic]
    pub recipient: Address,
    pub amount: i128,
    pub open_at: u64,
}

/// A gift became a vault. `Created` and `Contributed` follow for that vault.
#[contractevent]
pub struct Accepted {
    #[topic]
    pub giver: Address,
    #[topic]
    pub gift: u32,
    #[topic]
    pub recipient: Address,
    pub vault: u32,
}

#[contractevent]
pub struct TakenBack {
    #[topic]
    pub giver: Address,
    #[topic]
    pub gift: u32,
    #[topic]
    pub recipient: Address,
    pub amount: i128,
}

#[contract]
pub struct VaultsContract;

#[contractimpl]
impl VaultsContract {
    /// Sets the token, the early wait and the least anyone can put in for
    /// someone else, once, at deployment. None of them can change.
    pub fn __constructor(env: Env, token: Address, early_wait: u64, minimum: i128) {
        if early_wait == 0 || early_wait > MAX_EARLY_WAIT_SECONDS {
            panic_with_error!(&env, Error::InvalidEarlyWait);
        }
        if minimum <= 0 {
            panic_with_error!(&env, Error::InvalidAmount);
        }
        let store = env.storage().instance();
        store.set(&DataKey::Token, &token);
        store.set(&DataKey::EarlyWait, &early_wait);
        store.set(&DataKey::Minimum, &minimum);
    }

    /// Starts a vault and puts the first money in. Returns the vault's id,
    /// which counts up from 0 for each owner. Other people can't add money
    /// until `set_accepting`.
    pub fn create(env: Env, owner: Address, plan: Plan, first_amount: i128) -> Result<u32, Error> {
        owner.require_auth();
        check(&env, &plan)?;
        if first_amount <= 0 {
            return Err(Error::InvalidAmount);
        }
        let id = start(&env, &owner, plan, first_amount, None)?;
        pull(&env, &owner, first_amount);

        Deposited {
            owner,
            id,
            amount: first_amount,
            balance: first_amount,
        }
        .publish(&env);
        Ok(id)
    }

    /// The owner adds money before the date. Returns the new balance.
    pub fn deposit(env: Env, owner: Address, id: u32, amount: i128) -> Result<i128, Error> {
        owner.require_auth();
        let mut vault = load(&env, &owner, id)?;
        must_be_shut(&env, &vault)?;
        add(&mut vault, amount)?;
        save(&env, &owner, &vault);
        pull(&env, &owner, amount);

        Deposited {
            owner,
            id,
            amount,
            balance: vault.balance,
        }
        .publish(&env);
        Ok(vault.balance)
    }

    /// Someone else adds money. It belongs to the owner from then on, and can
    /// never be taken back. Returns the new balance.
    pub fn contribute(
        env: Env,
        from: Address,
        owner: Address,
        id: u32,
        amount: i128,
    ) -> Result<i128, Error> {
        from.require_auth();
        let mut vault = load(&env, &owner, id)?;
        must_be_shut(&env, &vault)?;
        if !vault.accepting || vault.early_at.is_some() {
            return Err(Error::NotAccepting);
        }
        if amount < Self::minimum(env.clone()) {
            return Err(Error::TooSmall);
        }
        add(&mut vault, amount)?;
        save(&env, &owner, &vault);
        pull(&env, &from, amount);

        Contributed {
            owner,
            id,
            from,
            amount,
            balance: vault.balance,
        }
        .publish(&env);
        Ok(vault.balance)
    }

    /// Chooses whether other people can add money, before the date.
    pub fn set_accepting(env: Env, owner: Address, id: u32, accepting: bool) -> Result<(), Error> {
        owner.require_auth();
        let mut vault = load(&env, &owner, id)?;
        must_be_shut(&env, &vault)?;
        vault.accepting = accepting;
        save(&env, &owner, &vault);

        AcceptingSet {
            owner,
            id,
            accepting,
        }
        .publish(&env);
        Ok(())
    }

    /// Takes some of the money before the date, where the rule allows it: any
    /// amount from a flexible vault, or the emergency share, once. Returns what
    /// is left.
    pub fn take(env: Env, owner: Address, id: u32, amount: i128) -> Result<i128, Error> {
        owner.require_auth();
        let mut vault = load(&env, &owner, id)?;
        must_be_shut(&env, &vault)?;
        if amount <= 0 {
            return Err(Error::InvalidAmount);
        }
        if amount > share(&vault)? {
            return Err(Error::TooMuch);
        }
        if let Rule::Emergency(_) = vault.plan.rule {
            vault.share_used = true;
        }
        vault.balance -= amount;
        save(&env, &owner, &vault);
        pay(&env, &owner, amount);

        Taken {
            owner,
            id,
            amount,
            balance: vault.balance,
        }
        .publish(&env);
        Ok(vault.balance)
    }

    /// Asks to open early, if the rule has a wait. Returns when it will open:
    /// after the early wait, or on the original date if that comes first.
    pub fn ask_early(env: Env, owner: Address, id: u32) -> Result<u64, Error> {
        owner.require_auth();
        let mut vault = load(&env, &owner, id)?;
        must_be_shut(&env, &vault)?;
        if !matches!(vault.plan.rule, Rule::Wait | Rule::Emergency(_)) {
            return Err(Error::NotAllowed);
        }
        if vault.early_at.is_some() {
            return Err(Error::AlreadyAsked);
        }
        let early_at = env
            .ledger()
            .timestamp()
            .checked_add(Self::early_wait(env.clone()))
            .ok_or(Error::Overflow)?
            .min(vault.plan.open_at);
        vault.early_at = Some(early_at);
        save(&env, &owner, &vault);

        EarlyAsked {
            owner,
            id,
            early_at,
        }
        .publish(&env);
        Ok(early_at)
    }

    /// Takes back a request to open early, while the vault is still shut.
    pub fn cancel_early(env: Env, owner: Address, id: u32) -> Result<(), Error> {
        owner.require_auth();
        let mut vault = load(&env, &owner, id)?;
        must_be_shut(&env, &vault)?;
        if vault.early_at.is_none() {
            return Err(Error::NotAsked);
        }
        vault.early_at = None;
        save(&env, &owner, &vault);

        EarlyCancelled { owner, id }.publish(&env);
        Ok(())
    }

    /// Finishes a vault whose day has come, or a flexible one at any time, and
    /// sends all of it to the owner. Returns the amount sent.
    pub fn open(env: Env, owner: Address, id: u32) -> Result<i128, Error> {
        owner.require_auth();
        let mut vault = load(&env, &owner, id)?;
        if vault.closed {
            return Err(Error::Closed);
        }
        if !can_open(&env, &vault) {
            return Err(Error::StillShut);
        }
        let amount = vault.balance;
        vault.balance = 0;
        vault.closed = true;
        save(&env, &owner, &vault);
        if amount > 0 {
            pay(&env, &owner, amount);
        }

        Opened { owner, id, amount }.publish(&env);
        Ok(amount)
    }

    /// Sets money aside for someone. It becomes their vault when they accept,
    /// and until then the giver can take it back. Returns the gift's id, which
    /// counts up from 0 for each giver.
    pub fn give(
        env: Env,
        giver: Address,
        recipient: Address,
        plan: Plan,
        amount: i128,
    ) -> Result<u32, Error> {
        giver.require_auth();
        check(&env, &plan)?;
        if !matches!(plan.rule, Rule::Wait | Rule::Strict) {
            return Err(Error::InvalidRule);
        }
        if giver == recipient || recipient == env.current_contract_address() {
            return Err(Error::WrongPerson);
        }
        if amount < Self::minimum(env.clone()) {
            return Err(Error::TooSmall);
        }
        let id = next(&env, &DataKey::GiftCount(giver.clone()))?;
        let open_at = plan.open_at;
        let gift = Gift {
            id,
            recipient: recipient.clone(),
            plan,
            amount,
            created_at: env.ledger().timestamp(),
            state: GiftState::Waiting,
        };
        save_gift(&env, &giver, &gift);
        pull(&env, &giver, amount);

        Given {
            giver,
            gift: id,
            recipient,
            amount,
            open_at,
        }
        .publish(&env);
        Ok(id)
    }

    /// The person a gift is for makes it theirs. Returns their new vault's id.
    /// This works after the date too, and the vault can then be opened at once.
    pub fn accept(env: Env, recipient: Address, giver: Address, gift: u32) -> Result<u32, Error> {
        recipient.require_auth();
        let mut g = waiting(&env, &giver, gift)?;
        if g.recipient != recipient {
            return Err(Error::WrongPerson);
        }
        g.state = GiftState::Accepted;
        save_gift(&env, &giver, &g);

        Accepted {
            giver: giver.clone(),
            gift,
            recipient: recipient.clone(),
            vault: Self::count(env.clone(), recipient.clone()),
        }
        .publish(&env);
        let id = start(&env, &recipient, g.plan, g.amount, Some(giver.clone()))?;
        Contributed {
            owner: recipient,
            id,
            from: giver,
            amount: g.amount,
            balance: g.amount,
        }
        .publish(&env);
        Ok(id)
    }

    /// The giver takes back a gift nobody has accepted. Returns the amount.
    pub fn take_back(env: Env, giver: Address, gift: u32) -> Result<i128, Error> {
        giver.require_auth();
        let mut g = waiting(&env, &giver, gift)?;
        g.state = GiftState::TakenBack;
        save_gift(&env, &giver, &g);
        pay(&env, &giver, g.amount);

        TakenBack {
            giver,
            gift,
            recipient: g.recipient,
            amount: g.amount,
        }
        .publish(&env);
        Ok(g.amount)
    }

    /// Moves `amount` from the owner into the vault every `every` seconds,
    /// `times` times, starting now. The owner approves the token allowance for
    /// exactly that total, on top of what their other vaults still need, until
    /// ledger `approve_until`. Replaces any automatic saving on this vault.
    pub fn start_auto(
        env: Env,
        owner: Address,
        id: u32,
        amount: i128,
        every: u64,
        times: u32,
        approve_until: u32,
    ) -> Result<(), Error> {
        owner.require_auth();
        let vault = load(&env, &owner, id)?;
        must_be_shut(&env, &vault)?;
        if amount <= 0 {
            return Err(Error::InvalidAmount);
        }
        let span = every.checked_mul(u64::from(times)).ok_or(Error::Overflow)?;
        if every < MIN_AUTO_SECONDS || times == 0 || span > MAX_AUTO_SECONDS {
            return Err(Error::BadSchedule);
        }
        let total = amount
            .checked_mul(i128::from(times))
            .ok_or(Error::Overflow)?;
        let key = DataKey::Auto(owner.clone(), id);
        let token = token_client(&env);
        let me = env.current_contract_address();
        let allowed = token
            .allowance(&owner, &me)
            .saturating_sub(remaining(&env, &key))
            .max(0)
            .checked_add(total)
            .ok_or(Error::Overflow)?;
        token.approve(&owner, &me, &allowed, &approve_until);

        let auto = AutoSave {
            amount,
            every,
            next: env.ledger().timestamp(),
            left: times,
        };
        save_auto(&env, &owner, id, &auto);
        AutoStarted {
            owner,
            id,
            amount,
            every,
            times,
        }
        .publish(&env);
        Ok(())
    }

    /// Stops an automatic saving and takes its share of the allowance back.
    /// Works whatever has happened to the vault.
    pub fn stop_auto(env: Env, owner: Address, id: u32, approve_until: u32) -> Result<(), Error> {
        owner.require_auth();
        let key = DataKey::Auto(owner.clone(), id);
        if !env.storage().persistent().has(&key) {
            return Err(Error::NoAutoSave);
        }
        let token = token_client(&env);
        let me = env.current_contract_address();
        let allowed = token
            .allowance(&owner, &me)
            .saturating_sub(remaining(&env, &key))
            .max(0);
        token.approve(&owner, &me, &allowed, &approve_until);
        env.storage().persistent().remove(&key);
        AutoStopped { owner, id }.publish(&env);
        Ok(())
    }

    /// Makes the saving that is due. Anyone may call it: the money can only go
    /// from the owner into their own vault, in the amount and no more often
    /// than they chose. Missed days are not caught up, and nothing moves while
    /// the owner has asked to open early. Returns the vault's new balance.
    pub fn run_auto(env: Env, owner: Address, id: u32) -> Result<i128, Error> {
        let key = DataKey::Auto(owner.clone(), id);
        let mut auto: AutoSave = env
            .storage()
            .persistent()
            .get(&key)
            .ok_or(Error::NoAutoSave)?;
        let mut vault = load(&env, &owner, id)?;
        must_be_shut(&env, &vault)?;
        if vault.early_at.is_some() {
            return Err(Error::NotAllowed);
        }
        let now = env.ledger().timestamp();
        if now < auto.next {
            return Err(Error::TooSoon);
        }
        add(&mut vault, auto.amount)?;
        save(&env, &owner, &vault);
        let amount = auto.amount;
        auto.left -= 1;
        if auto.left == 0 {
            env.storage().persistent().remove(&key);
        } else {
            auto.next = now.checked_add(auto.every).ok_or(Error::Overflow)?;
            save_auto(&env, &owner, id, &auto);
        }
        let me = env.current_contract_address();
        token_client(&env).transfer_from(&me, &owner, &me, &amount);

        Deposited {
            owner,
            id,
            amount,
            balance: vault.balance,
        }
        .publish(&env);
        Ok(vault.balance)
    }

    /// The automatic saving on a vault, if there is one.
    pub fn get_auto(env: Env, owner: Address, id: u32) -> Option<AutoSave> {
        env.storage().persistent().get(&DataKey::Auto(owner, id))
    }

    /// Keeps a vault's record live on the ledger. Anyone may call it, and it
    /// changes nothing else.
    pub fn keep_alive(env: Env, owner: Address, id: u32) -> Result<(), Error> {
        load(&env, &owner, id)?;
        extend(
            &env,
            &DataKey::Vault(owner.clone(), id),
            &DataKey::Count(owner),
        );
        Ok(())
    }

    /// Keeps a gift's record live, in the same way.
    pub fn keep_gift_alive(env: Env, giver: Address, gift: u32) -> Result<(), Error> {
        load_gift(&env, &giver, gift)?;
        extend(
            &env,
            &DataKey::Gift(giver.clone(), gift),
            &DataKey::GiftCount(giver),
        );
        Ok(())
    }

    /// One vault.
    pub fn get(env: Env, owner: Address, id: u32) -> Result<Vault, Error> {
        load(&env, &owner, id)
    }

    /// An owner's vaults from id `start`, oldest first, at most 20 at a time.
    pub fn list(env: Env, owner: Address, start: u32, limit: u32) -> Vec<Vault> {
        let mut out = Vec::new(&env);
        for id in page(start, limit, Self::count(env.clone(), owner.clone())) {
            if let Ok(vault) = load(&env, &owner, id) {
                out.push_back(vault);
            }
        }
        out
    }

    /// How many vaults an owner has ever started or accepted.
    pub fn count(env: Env, owner: Address) -> u32 {
        counted(&env, &DataKey::Count(owner))
    }

    /// Whether `open` would work right now.
    pub fn is_open(env: Env, owner: Address, id: u32) -> Result<bool, Error> {
        let vault = load(&env, &owner, id)?;
        Ok(!vault.closed && can_open(&env, &vault))
    }

    /// The most `take` would allow right now.
    pub fn can_take(env: Env, owner: Address, id: u32) -> Result<i128, Error> {
        let vault = load(&env, &owner, id)?;
        if must_be_shut(&env, &vault).is_err() {
            return Ok(0);
        }
        Ok(share(&vault).unwrap_or(0))
    }

    /// One gift.
    pub fn get_gift(env: Env, giver: Address, gift: u32) -> Result<Gift, Error> {
        load_gift(&env, &giver, gift)
    }

    /// A giver's gifts from id `start`, oldest first, at most 20 at a time.
    pub fn list_gifts(env: Env, giver: Address, start: u32, limit: u32) -> Vec<Gift> {
        let mut out = Vec::new(&env);
        for id in page(start, limit, Self::count_gifts(env.clone(), giver.clone())) {
            if let Ok(gift) = load_gift(&env, &giver, id) {
                out.push_back(gift);
            }
        }
        out
    }

    /// How many gifts someone has ever given.
    pub fn count_gifts(env: Env, giver: Address) -> u32 {
        counted(&env, &DataKey::GiftCount(giver))
    }

    /// The token every vault holds.
    pub fn token(env: Env) -> Address {
        env.storage().instance().get(&DataKey::Token).unwrap()
    }

    /// Seconds between asking to open early and being able to.
    pub fn early_wait(env: Env) -> u64 {
        env.storage().instance().get(&DataKey::EarlyWait).unwrap()
    }

    /// The least anyone can put in for someone else.
    pub fn minimum(env: Env) -> i128 {
        env.storage().instance().get(&DataKey::Minimum).unwrap()
    }
}

/// Checks everything someone chose.
fn check(env: &Env, plan: &Plan) -> Result<(), Error> {
    if plan.name.is_empty() || plan.name.len() > MAX_NAME_BYTES {
        return Err(Error::InvalidName);
    }
    if plan.target <= 0 {
        return Err(Error::InvalidAmount);
    }
    let longest = match plan.rule {
        Rule::Emergency(10 | 25 | 50) | Rule::Flexible | Rule::Wait => MAX_LOCK_SECONDS,
        Rule::Emergency(_) => return Err(Error::InvalidRule),
        Rule::Strict => MAX_STRICT_SECONDS,
    };
    let now = env.ledger().timestamp();
    if plan.open_at <= now || plan.open_at - now > longest {
        return Err(Error::InvalidOpenDate);
    }
    Ok(())
}

/// Records a new vault. The money must arrive in the same call, or already be
/// here as a gift.
fn start(
    env: &Env,
    owner: &Address,
    plan: Plan,
    amount: i128,
    giver: Option<Address>,
) -> Result<u32, Error> {
    let id = next(env, &DataKey::Count(owner.clone()))?;
    let created = Created {
        owner: owner.clone(),
        id,
        rule: plan.rule,
        open_at: plan.open_at,
        target: plan.target,
    };
    let vault = Vault {
        id,
        plan,
        balance: amount,
        total_saved: amount,
        created_at: env.ledger().timestamp(),
        early_at: None,
        share_used: false,
        accepting: false,
        giver,
        closed: false,
    };
    save(env, owner, &vault);
    created.publish(env);
    Ok(id)
}

fn add(vault: &mut Vault, amount: i128) -> Result<(), Error> {
    if amount <= 0 {
        return Err(Error::InvalidAmount);
    }
    vault.balance = vault.balance.checked_add(amount).ok_or(Error::Overflow)?;
    vault.total_saved = vault
        .total_saved
        .checked_add(amount)
        .ok_or(Error::Overflow)?;
    Ok(())
}

/// The most the rule lets the owner take before the date.
fn share(vault: &Vault) -> Result<i128, Error> {
    match vault.plan.rule {
        Rule::Flexible => Ok(vault.balance),
        Rule::Emergency(_) if vault.share_used => Err(Error::AlreadyTaken),
        // Dividing first can't overflow. The remainder is added back so that
        // small balances are exact too.
        Rule::Emergency(percent) => {
            let p = i128::from(percent);
            Ok(vault.balance / 100 * p + vault.balance % 100 * p / 100)
        }
        Rule::Wait | Rule::Strict => Err(Error::NotAllowed),
    }
}

/// Whether the date, or the end of an early wait, has come.
fn day_has_come(env: &Env, vault: &Vault) -> bool {
    let now = env.ledger().timestamp();
    now >= vault.plan.open_at || vault.early_at.is_some_and(|at| now >= at)
}

fn can_open(env: &Env, vault: &Vault) -> bool {
    vault.plan.rule == Rule::Flexible || day_has_come(env, vault)
}

fn must_be_shut(env: &Env, vault: &Vault) -> Result<(), Error> {
    if vault.closed {
        Err(Error::Closed)
    } else if day_has_come(env, vault) {
        Err(Error::AlreadyOpen)
    } else {
        Ok(())
    }
}

fn token_client(env: &Env) -> token::TokenClient<'_> {
    token::TokenClient::new(env, &VaultsContract::token(env.clone()))
}

fn pull(env: &Env, from: &Address, amount: i128) {
    token_client(env).transfer(from, env.current_contract_address(), &amount);
}

fn pay(env: &Env, to: &Address, amount: i128) {
    token_client(env).transfer(&env.current_contract_address(), to, &amount);
}

/// What an automatic saving may still move.
fn remaining(env: &Env, key: &DataKey) -> i128 {
    env.storage()
        .persistent()
        .get::<_, AutoSave>(key)
        .map_or(0, |a| a.amount.saturating_mul(i128::from(a.left)))
}

fn save_auto(env: &Env, owner: &Address, id: u32, auto: &AutoSave) {
    let key = DataKey::Auto(owner.clone(), id);
    env.storage().persistent().set(&key, auto);
    extend(env, &key, &DataKey::Count(owner.clone()));
}

fn page(start: u32, limit: u32, count: u32) -> core::ops::Range<u32> {
    start..start.saturating_add(limit.min(MAX_PAGE)).min(count)
}

fn counted(env: &Env, key: &DataKey) -> u32 {
    env.storage().persistent().get(key).unwrap_or(0)
}

/// Uses up one id.
fn next(env: &Env, key: &DataKey) -> Result<u32, Error> {
    let id = counted(env, key);
    let after = id.checked_add(1).ok_or(Error::Overflow)?;
    env.storage().persistent().set(key, &after);
    Ok(id)
}

fn load(env: &Env, owner: &Address, id: u32) -> Result<Vault, Error> {
    env.storage()
        .persistent()
        .get(&DataKey::Vault(owner.clone(), id))
        .ok_or(Error::VaultNotFound)
}

fn save(env: &Env, owner: &Address, vault: &Vault) {
    let key = DataKey::Vault(owner.clone(), vault.id);
    env.storage().persistent().set(&key, vault);
    extend(env, &key, &DataKey::Count(owner.clone()));
}

fn load_gift(env: &Env, giver: &Address, id: u32) -> Result<Gift, Error> {
    env.storage()
        .persistent()
        .get(&DataKey::Gift(giver.clone(), id))
        .ok_or(Error::GiftNotFound)
}

fn waiting(env: &Env, giver: &Address, id: u32) -> Result<Gift, Error> {
    let gift = load_gift(env, giver, id)?;
    if gift.state != GiftState::Waiting {
        return Err(Error::GiftFinished);
    }
    Ok(gift)
}

fn save_gift(env: &Env, giver: &Address, gift: &Gift) {
    let key = DataKey::Gift(giver.clone(), gift.id);
    env.storage().persistent().set(&key, gift);
    extend(env, &key, &DataKey::GiftCount(giver.clone()));
}

/// Extends a record, its owner's counter and the contract itself as far as the
/// network allows. An entry that still runs out is archived, never deleted, and
/// can be restored.
fn extend(env: &Env, record: &DataKey, counter: &DataKey) {
    let max = env.storage().max_ttl();
    let store = env.storage().persistent();
    store.extend_ttl(record, max / 2, max);
    store.extend_ttl(counter, max / 2, max);
    env.storage().instance().extend_ttl(max / 2, max);
}
