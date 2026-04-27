import * as SecureStore from 'expo-secure-store';

const API_URL = process.env.EXPO_PUBLIC_API_URL ?? 'http://localhost:8000';

interface GraphQLError {
  message?: string;
}

export async function graphqlRequest<T>(query: string, variables: Record<string, unknown> = {}): Promise<T> {
  const token = await SecureStore.getItemAsync('access_token');
  const response = await fetch(`${API_URL}/api/graphql`, {
    method: 'POST',
    headers: {
      'Content-Type': 'application/json',
      ...(token ? { Authorization: `Bearer ${token}` } : {}),
    },
    body: JSON.stringify({ query, variables }),
  });

  const payload = await response.json();
  if (!response.ok || payload.errors?.length) {
    const firstError = (payload.errors as GraphQLError[] | undefined)?.[0]?.message;
    throw new Error(firstError ?? 'GraphQL request failed');
  }

  return payload.data as T;
}

export async function getActiveEntityId(): Promise<string | null> {
  return SecureStore.getItemAsync('active_entity_id');
}
