#![no_std]
//! Breakday vaults: savings that stay shut until a date the saver picks.
//!
//! The contract has no admin, no upgrade function and no fee. Money that goes
//! into a vault can only ever go back to the address that owns the vault.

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
/// Longest wait after asking to open early: 30 days.
pub const MAX_EARLY_WAIT_SECONDS: u64 = 30 * 86_400;
/// Most vaults returned by one `list` call.
pub const MAX_PAGE: u32 = 20;

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq, PartialOrd, Ord)]
#[repr(u32)]
pub enum Error {
    /// No vault has this owner and id.
    VaultNotFound = 1,
    /// Amounts must be above zero.
    InvalidAmount = 2,
    /// The date must be in the future and at most five years away.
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
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Vault {
    pub id: u32,
    pub name: String,
    /// Which icon an app should show. The contract gives it no meaning.
    pub kind: u32,
    /// What the saver hopes to reach. It is a goal, not a rule.
    pub target: i128,
    /// What the vault holds now. Zero once closed.
    pub balance: i128,
    /// What was put in over the life of the vault.
    pub total_saved: i128,
    pub created_at: u64,
    pub open_at: u64,
    /// When it opens early, if the owner has asked.
    pub early_at: Option<u64>,
    pub closed: bool,
}

#[contracttype]
#[derive(Clone)]
enum DataKey {
    Token,
    EarlyWait,
    Count(Address),
    Vault(Address, u32),
}

#[contractevent]
pub struct Created {
    #[topic]
    pub owner: Address,
    #[topic]
    pub id: u32,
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

#[contract]
pub struct VaultContract;

#[contractimpl]
impl VaultContract {
    /// Sets the token and the early wait once, at deployment. Neither can change.
    pub fn __constructor(env: Env, token: Address, early_wait: u64) {
        if early_wait == 0 || early_wait > MAX_EARLY_WAIT_SECONDS {
            panic_with_error!(&env, Error::InvalidEarlyWait);
        }
        let store = env.storage().instance();
        store.set(&DataKey::Token, &token);
        store.set(&DataKey::EarlyWait, &early_wait);
    }

    /// Starts a vault and puts the first money in. Returns the vault's id,
    /// which counts up from 0 for each owner.
    pub fn create(
        env: Env,
        owner: Address,
        name: String,
        kind: u32,
        target: i128,
        open_at: u64,
        first_amount: i128,
    ) -> Result<u32, Error> {
        owner.require_auth();
        if name.is_empty() || name.len() > MAX_NAME_BYTES {
            return Err(Error::InvalidName);
        }
        if target <= 0 || first_amount <= 0 {
            return Err(Error::InvalidAmount);
        }
        let now = env.ledger().timestamp();
        if open_at <= now || open_at - now > MAX_LOCK_SECONDS {
            return Err(Error::InvalidOpenDate);
        }

        let count_key = DataKey::Count(owner.clone());
        let id: u32 = env.storage().persistent().get(&count_key).unwrap_or(0);
        let next = id.checked_add(1).ok_or(Error::Overflow)?;
        env.storage().persistent().set(&count_key, &next);

        let vault = Vault {
            id,
            name,
            kind,
            target,
            balance: first_amount,
            total_saved: first_amount,
            created_at: now,
            open_at,
            early_at: None,
            closed: false,
        };
        save(&env, &owner, &vault);
        pull(&env, &owner, first_amount);

        Created {
            owner: owner.clone(),
            id,
            open_at,
            target,
        }
        .publish(&env);
        Deposited {
            owner,
            id,
            amount: first_amount,
            balance: first_amount,
        }
        .publish(&env);
        Ok(id)
    }

    /// Adds money to a vault that is still shut. Returns the new balance.
    pub fn deposit(env: Env, owner: Address, id: u32, amount: i128) -> Result<i128, Error> {
        owner.require_auth();
        if amount <= 0 {
            return Err(Error::InvalidAmount);
        }
        let mut vault = load(&env, &owner, id)?;
        must_be_shut(&env, &vault)?;
        vault.balance = vault.balance.checked_add(amount).ok_or(Error::Overflow)?;
        vault.total_saved = vault
            .total_saved
            .checked_add(amount)
            .ok_or(Error::Overflow)?;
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

    /// Asks to open a vault early. Returns when it will open: after the early
    /// wait, or on the original date if that comes first.
    pub fn ask_early(env: Env, owner: Address, id: u32) -> Result<u64, Error> {
        owner.require_auth();
        let mut vault = load(&env, &owner, id)?;
        must_be_shut(&env, &vault)?;
        if vault.early_at.is_some() {
            return Err(Error::AlreadyAsked);
        }
        let early_at = env
            .ledger()
            .timestamp()
            .checked_add(Self::early_wait(env.clone()))
            .ok_or(Error::Overflow)?
            .min(vault.open_at);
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

    /// Opens a vault whose day has come and sends all of it to the owner.
    /// Returns the amount sent. The vault is then finished.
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
        token_client(&env).transfer(&env.current_contract_address(), &owner, &amount);

        Opened { owner, id, amount }.publish(&env);
        Ok(amount)
    }

    /// Keeps a vault's record live on the ledger. Anyone may call it, and it
    /// changes nothing else.
    pub fn keep_alive(env: Env, owner: Address, id: u32) -> Result<(), Error> {
        load(&env, &owner, id)?;
        extend(&env, &owner, id);
        Ok(())
    }

    /// One vault.
    pub fn get(env: Env, owner: Address, id: u32) -> Result<Vault, Error> {
        load(&env, &owner, id)
    }

    /// An owner's vaults from id `start`, oldest first, at most 20 at a time.
    pub fn list(env: Env, owner: Address, start: u32, limit: u32) -> Vec<Vault> {
        let end = start
            .saturating_add(limit.min(MAX_PAGE))
            .min(Self::count(env.clone(), owner.clone()));
        let mut out = Vec::new(&env);
        for id in start..end {
            if let Ok(vault) = load(&env, &owner, id) {
                out.push_back(vault);
            }
        }
        out
    }

    /// How many vaults an owner has ever started.
    pub fn count(env: Env, owner: Address) -> u32 {
        env.storage()
            .persistent()
            .get(&DataKey::Count(owner))
            .unwrap_or(0)
    }

    /// Whether `open` would work right now.
    pub fn is_open(env: Env, owner: Address, id: u32) -> Result<bool, Error> {
        let vault = load(&env, &owner, id)?;
        Ok(!vault.closed && can_open(&env, &vault))
    }

    /// The token every vault holds.
    pub fn token(env: Env) -> Address {
        env.storage().instance().get(&DataKey::Token).unwrap()
    }

    /// Seconds between asking to open early and being able to.
    pub fn early_wait(env: Env) -> u64 {
        env.storage().instance().get(&DataKey::EarlyWait).unwrap()
    }
}

fn can_open(env: &Env, vault: &Vault) -> bool {
    let now = env.ledger().timestamp();
    now >= vault.open_at || vault.early_at.is_some_and(|at| now >= at)
}

fn must_be_shut(env: &Env, vault: &Vault) -> Result<(), Error> {
    if vault.closed {
        Err(Error::Closed)
    } else if can_open(env, vault) {
        Err(Error::AlreadyOpen)
    } else {
        Ok(())
    }
}

fn token_client(env: &Env) -> token::TokenClient<'_> {
    token::TokenClient::new(env, &VaultContract::token(env.clone()))
}

fn pull(env: &Env, owner: &Address, amount: i128) {
    token_client(env).transfer(owner, env.current_contract_address(), &amount);
}

fn load(env: &Env, owner: &Address, id: u32) -> Result<Vault, Error> {
    env.storage()
        .persistent()
        .get(&DataKey::Vault(owner.clone(), id))
        .ok_or(Error::VaultNotFound)
}

fn save(env: &Env, owner: &Address, vault: &Vault) {
    env.storage()
        .persistent()
        .set(&DataKey::Vault(owner.clone(), vault.id), vault);
    extend(env, owner, vault.id);
}

/// Extends the vault, the owner's counter and the contract itself as far as the
/// network allows. An entry that still runs out is archived, never deleted, and
/// can be restored.
fn extend(env: &Env, owner: &Address, id: u32) {
    let max = env.storage().max_ttl();
    let store = env.storage().persistent();
    store.extend_ttl(&DataKey::Vault(owner.clone(), id), max / 2, max);
    store.extend_ttl(&DataKey::Count(owner.clone()), max / 2, max);
    env.storage().instance().extend_ttl(max / 2, max);
}
