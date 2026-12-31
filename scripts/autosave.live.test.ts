/**
 * One automatic saving on Testnet, start to finish. The workflow copies this into the app's tests, with the
 * backend checked out beside the app, so it runs the code both of them really use. Every account is new and temporary.
 */
import { Keypair, TransactionBuilder } from '@stellar/stellar-sdk';
import { expect, test } from 'vitest';
import { StellarChain } from '../../backend/src/chain';
import { ChainStore } from '../src/chain';
import { config } from '../src/config';
import { units } from '../src/money';

test('the app starts an automatic saving, the backend makes it, and the app stops it', { timeout: 300_000 }, async () => {
  expect(config.autoId, 'VITE_AUTO_CONTRACT_ID').not.toBe('');
  const owner = Keypair.random(), keeper = Keypair.random();
  expect((await fetch(`${config.friendbotUrl}?addr=${keeper.publicKey()}`)).ok).toBe(true);
  const store = new ChainStore({
    address: owner.publicKey(),
    async sign(xdr) { const tx = TransactionBuilder.fromXDR(xdr, config.passphrase); tx.sign(owner); return tx.toXDR(); },
  });
  const chain = new StellarChain({ rpcUrl: config.rpcUrl, contractId: config.contractId, vaultsContractId: config.vaultsId, autoContractId: config.autoId, passphrase: config.passphrase, keeper });

  await store.getTestMoney();
  const id = await store.create({ kind: 'school', name: 'Auto-save check', target: units(40), openAt: Date.now() + 30 * 86_400_000, first: units(10), rule: 'wait', percent: 0 });
  await store.startAuto(id, units(1), 86_400, 3);
  expect(await store.autoSave(id)).toMatchObject({ amount: units(1), every: 86_400, left: 3 });
  expect(await chain.autoSave(owner.publicKey(), id)).not.toBeNull();

  await chain.runAuto(owner.publicKey(), id);
  await store.refresh();
  expect(store.vaults[0]).toMatchObject({ saved: units(11), accepting: true });
  expect(store.wallet).toBe(units(39));
  expect(await store.autoSave(id)).toMatchObject({ left: 2 });

  // A second one the same day is refused, and nothing moves.
  await expect(chain.runAuto(owner.publicKey(), id)).rejects.toThrow();
  await store.refresh();
  expect(store.wallet).toBe(units(39));

  await store.stopAuto(id);
  expect(await store.autoSave(id)).toBeNull();
  await expect(chain.runAuto(owner.publicKey(), id)).rejects.toThrow();
});
