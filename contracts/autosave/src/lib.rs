//! Automatic saving into the vaults of the second contract.
//!
//! The owner approves an amount, how often and how many times. Anyone may then
//! make the saving that is due. The money can only go from the owner into their
//! own vault: it passes through this contract inside one transaction and is
//! handed to the vaults contract as a contribution, so the vault's own rules
//! still decide whether it may come in.
//!
//! There is no admin, no upgrade, no pause and no fee.
#![no_std]

use soroban_sdk::{
    auth::{ContractContext, InvokerContractAuthEntry, SubContractInvocation},
    contract, contractclient, contracterror, contractevent, contractimpl, contracttype,
    token::TokenClient,
    vec, Address, Env, IntoVal, Symbol,
};

#[cfg(test)]
mod test;

/// Shortest time between two savings: one day.
pub const MIN_SECONDS: u64 = 86_400;
/// Longest a saving can run before the owner approves it again. A token
/// approval can't outlive the network's longest entry, about six months.
pub const MAX_SECONDS: u64 = 180 * 86_400;

/// The only parts of the vaults contract used here.
#[contractclient(name = "VaultsClient")]
pub trait Vaults {
    fn contribute(env: Env, from: Address, owner: Address, id: u32, amount: i128) -> i128;
    fn minimum(env: Env) -> i128;
}

#[contracterror]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum Error {
    /// This vault has no automatic saving.
    NoAutoSave = 1,
    /// The next saving isn't due yet.
    TooSoon = 2,
    /// Save at most once a day, and for at most 180 days in all.
    BadSchedule = 3,
    /// Below the least a vault takes from a contribution.
    TooSmall = 4,
    /// A number would be too large.
    Overflow = 5,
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

#[contracttype]
#[derive(Clone)]
pub enum DataKey {
    Token,
    Vaults,
    Auto(Address, u32),
}

#[contractevent]
pub struct Started {
    #[topic]
    pub owner: Address,
    #[topic]
    pub id: u32,
    pub amount: i128,
    pub every: u64,
    pub times: u32,
}

#[contractevent]
pub struct Stopped {
    #[topic]
    pub owner: Address,
    #[topic]
    pub id: u32,
}

#[contract]
pub struct AutoSaveContract;

#[contractimpl]
impl AutoSaveContract {
    pub fn __constructor(env: Env, token: Address, vaults: Address) {
        env.storage().instance().set(&DataKey::Token, &token);
        env.storage().instance().set(&DataKey::Vaults, &vaults);
    }

    /// Saves `amount` into the vault every `every` seconds, `times` times,
    /// starting now. The owner approves this contract to take exactly that
    /// total, on top of what their other savings still need, until ledger
    /// `approve_until`. Replaces any saving already set for this vault. The
    /// vault must accept money from others, or `run` will fail.
    pub fn start(
        env: Env,
        owner: Address,
        id: u32,
        amount: i128,
        every: u64,
        times: u32,
        approve_until: u32,
    ) -> Result<(), Error> {
        owner.require_auth();
        if amount < vaults(&env).minimum() {
            return Err(Error::TooSmall);
        }
        let span = every.checked_mul(u64::from(times)).ok_or(Error::Overflow)?;
        if every < MIN_SECONDS || times == 0 || span > MAX_SECONDS {
            return Err(Error::BadSchedule);
        }
        let total = amount
            .checked_mul(i128::from(times))
            .ok_or(Error::Overflow)?;
        let key = DataKey::Auto(owner.clone(), id);
        approve(&env, &owner, &key, total, approve_until)?;
        let auto = AutoSave {
            amount,
            every,
            next: env.ledger().timestamp(),
            left: times,
        };
        save(&env, &key, &auto);
        Started {
            owner,
            id,
            amount,
            every,
            times,
        }
        .publish(&env);
        Ok(())
    }

    /// Stops a saving and takes its share of the approval back.
    pub fn stop(env: Env, owner: Address, id: u32, approve_until: u32) -> Result<(), Error> {
        owner.require_auth();
        let key = DataKey::Auto(owner.clone(), id);
        if !env.storage().persistent().has(&key) {
            return Err(Error::NoAutoSave);
        }
        approve(&env, &owner, &key, 0, approve_until)?;
        env.storage().persistent().remove(&key);
        Stopped { owner, id }.publish(&env);
        Ok(())
    }

    /// Makes the saving that is due. Anyone may call it: the amount, the vault
    /// and the schedule are the owner's. Missed days are not caught up. It
    /// fails, and moves nothing, if the vault no longer takes money: after its
    /// date, while an early opening is waiting, or with contributions off.
    pub fn run(env: Env, owner: Address, id: u32) -> Result<i128, Error> {
        let key = DataKey::Auto(owner.clone(), id);
        let mut auto: AutoSave = env
            .storage()
            .persistent()
            .get(&key)
            .ok_or(Error::NoAutoSave)?;
        let now = env.ledger().timestamp();
        if now < auto.next {
            return Err(Error::TooSoon);
        }
        let amount = auto.amount;
        auto.left -= 1;
        if auto.left == 0 {
            env.storage().persistent().remove(&key);
        } else {
            auto.next = now.checked_add(auto.every).ok_or(Error::Overflow)?;
            save(&env, &key, &auto);
        }

        let token = address(&env, &DataKey::Token);
        let vaults_id = address(&env, &DataKey::Vaults);
        let me = env.current_contract_address();
        TokenClient::new(&env, &token).transfer_from(&me, &owner, &me, &amount);
        // The vaults contract collects the money from here, in the same transaction.
        env.authorize_as_current_contract(vec![
            &env,
            InvokerContractAuthEntry::Contract(SubContractInvocation {
                context: ContractContext {
                    contract: token,
                    fn_name: Symbol::new(&env, "transfer"),
                    args: (me.clone(), vaults_id, amount).into_val(&env),
                },
                sub_invocations: vec![&env],
            }),
        ]);
        Ok(vaults(&env).contribute(&me, &owner, &id, &amount))
    }

    /// The saving set for a vault, if there is one.
    pub fn get(env: Env, owner: Address, id: u32) -> Option<AutoSave> {
        env.storage().persistent().get(&DataKey::Auto(owner, id))
    }
}

fn address(env: &Env, key: &DataKey) -> Address {
    env.storage()
        .instance()
        .get(key)
        .expect("set at deployment")
}

fn vaults(env: &Env) -> VaultsClient<'_> {
    VaultsClient::new(env, &address(env, &DataKey::Vaults))
}

/// Sets the approval to what the owner's other savings still need, plus `more`.
fn approve(
    env: &Env,
    owner: &Address,
    replaced: &DataKey,
    more: i128,
    until: u32,
) -> Result<(), Error> {
    let token = TokenClient::new(env, &address(env, &DataKey::Token));
    let me = env.current_contract_address();
    let old = env
        .storage()
        .persistent()
        .get::<_, AutoSave>(replaced)
        .map_or(0, |a| a.amount.saturating_mul(i128::from(a.left)));
    let allowed = token
        .allowance(owner, &me)
        .saturating_sub(old)
        .max(0)
        .checked_add(more)
        .ok_or(Error::Overflow)?;
    token.approve(owner, &me, &allowed, &until);
    Ok(())
}

fn save(env: &Env, key: &DataKey, auto: &AutoSave) {
    let max = env.storage().max_ttl();
    env.storage().persistent().set(key, auto);
    env.storage().persistent().extend_ttl(key, max / 2, max);
    env.storage().instance().extend_ttl(max / 2, max);
}
