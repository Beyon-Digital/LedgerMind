import React from 'react';
import { RelayEnvironmentProvider } from 'react-relay';
import { relayEnvironment } from './environment';

export function RelayProvider({ children }: { children: React.ReactNode }) {
  return (
    <RelayEnvironmentProvider environment={relayEnvironment}>
      {children}
    </RelayEnvironmentProvider>
  );
}
