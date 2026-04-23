import { Network, Observable } from 'relay-runtime';
import { createClient } from 'graphql-ws';
import * as SecureStore from 'expo-secure-store';

const API_URL = process.env.EXPO_PUBLIC_API_URL ?? 'http://localhost:8000';
const HTTP_URL = `${API_URL}/api/graphql`;
const WS_URL = HTTP_URL.replace(/^http/, 'ws');

const wsClient = createClient({
  url: WS_URL,
  connectionParams: async () => {
    const token = await SecureStore.getItemAsync('access_token');
    return token ? { Authorization: `Bearer ${token}` } : {};
  },
  retryAttempts: 10,
  shouldRetry: () => true,
});

async function getToken(): Promise<string | null> {
  return SecureStore.getItemAsync('access_token');
}

function fetchQuery(request: any, variables: any) {
  return Observable.from(
    getToken().then((token) =>
      fetch(HTTP_URL, {
        method: 'POST',
        headers: {
          'Content-Type': 'application/json',
          ...(token ? { Authorization: `Bearer ${token}` } : {}),
        },
        body: JSON.stringify({ query: request.text, variables }),
      }).then((r) => r.json())
    )
  );
}

function subscribeQuery(request: any, variables: any) {
  return Observable.create<any>((sink) => {
    return wsClient.subscribe({ query: request.text!, variables }, sink as any);
  });
}

export const network = Network.create(fetchQuery, subscribeQuery);
