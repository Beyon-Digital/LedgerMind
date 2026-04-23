import { Network, Observable } from 'relay-runtime';
import { createClient } from 'graphql-ws';

const WS_URL = (import.meta.env.VITE_API_URL ?? 'http://localhost:8000')
  .replace(/^https?/, (m: string) => (m === 'https' ? 'wss' : 'ws')) + '/api/graphql';

const HTTP_URL = (import.meta.env.VITE_API_URL ?? 'http://localhost:8000') + '/api/graphql';

const wsClient = createClient({
  url: WS_URL,
  connectionParams: () => {
    const token = localStorage.getItem('access_token');
    return token ? { Authorization: `Bearer ${token}` } : {};
  },
  retryAttempts: 10,
  shouldRetry: () => true,
});

function fetchQuery(request: any, variables: any) {
  const token = localStorage.getItem('access_token');
  return Observable.from(
    fetch(HTTP_URL, {
      method: 'POST',
      headers: {
        'Content-Type': 'application/json',
        ...(token ? { Authorization: `Bearer ${token}` } : {}),
      },
      body: JSON.stringify({ query: request.text, variables }),
    }).then((r) => r.json())
  );
}

function subscribeQuery(request: any, variables: any) {
  return Observable.create<any>((sink) => {
    return wsClient.subscribe({ query: request.text!, variables }, sink as any);
  });
}

export const network = Network.create(fetchQuery, subscribeQuery);
