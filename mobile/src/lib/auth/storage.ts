import * as SecureStore from 'expo-secure-store';

export const AuthStorage = {
  async getToken(): Promise<string | null> {
    return SecureStore.getItemAsync('access_token');
  },
  async setToken(token: string): Promise<void> {
    return SecureStore.setItemAsync('access_token', token);
  },
  async clearToken(): Promise<void> {
    return SecureStore.deleteItemAsync('access_token');
  },
};
