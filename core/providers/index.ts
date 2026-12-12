import type { Provider } from '../types';
import type { ProviderAdapter, ProviderInfo } from './types';
import { resolveExecutable } from './executable';

const choiceList = new Intl.ListFormat('en', { type: 'disjunction' });

export function formatProviderChoice(labels: readonly string[]): string {
  if (labels.length === 0) {
    return 'No agent providers are configured.';
  }
  return `Choose ${choiceList.format(labels)}.`;
}

export function createProviderRegistry<Id extends string>(
  list: readonly ProviderAdapter<Id>[],
) {
  const map = new Map<string, ProviderAdapter<Id>>(
    list.map((adapter) => [adapter.id, adapter]),
  );
  const invalidMessage = () =>
    formatProviderChoice(list.map((adapter) => adapter.label));

  function isProvider(value: unknown): value is Id {
    return typeof value === 'string' && map.has(value);
  }

  function providerAdapter(id: Id): ProviderAdapter<Id> {
    const adapter = map.get(id);
    if (!adapter) {
      throw new Error(invalidMessage());
    }
    return adapter;
  }

  async function executable(id: Id): Promise<string> {
    return resolveExecutable(providerAdapter(id));
  }

  async function providers(): Promise<ProviderInfo<Id>[]> {
    return Promise.all(
      list.map(async (adapter) => ({
        id: adapter.id,
        label: adapter.label,
        transport: adapter.transport,
        installHint: adapter.installHint,
        available: await resolveExecutable(adapter).then(
          () => true,
          () => false,
        ),
        capabilities: { ...adapter.capabilities },
      })),
    );
  }

  return {
    list,
    isProvider,
    providerAdapter,
    executable,
    providers,
  };
}

const registry = createProviderRegistry<Provider>([]);

export const providerList = registry.list;
export const isProvider = registry.isProvider;
export const providerAdapter = registry.providerAdapter;
export const executable = registry.executable;
export const providers = registry.providers;
