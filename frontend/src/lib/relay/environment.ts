import { Environment, RecordSource, Store } from 'relay-runtime';
import { network } from './network';

export const relayEnvironment = new Environment({
  network,
  store: new Store(new RecordSource()),
});
