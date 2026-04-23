# LedgerMind — Expo Native App Guidelines

> **Living document.** Update when Expo SDK version, navigation patterns, or mobile-specific conventions change.
> The Expo app is a **native companion** to the web frontend — not a replacement. The web frontend remains unchanged.

---

## Table of Contents

1. [Overview](#1-overview)
2. [Technology Stack](#2-technology-stack)
3. [Repository Layout](#3-repository-layout)
4. [Relay Environment Setup](#4-relay-environment-setup)
5. [Navigation Structure](#5-navigation-structure)
6. [Secure Token Storage](#6-secure-token-storage)
7. [Expo UI Design System](#7-expo-ui-design-system)
8. [i18n Integration](#8-i18n-integration)
9. [File Picker & Attachment Upload](#9-file-picker--attachment-upload)
10. [Push Notifications](#10-push-notifications)
11. [Screen Implementation Pattern](#11-screen-implementation-pattern)
12. [Chat on Mobile](#12-chat-on-mobile)
13. [Biometric Auth (Phase 2)](#13-biometric-auth-phase-2)
14. [Code Sharing Strategy](#14-code-sharing-strategy)
15. [Building & Running](#15-building--running)

---

## 1. Overview

The LedgerMind Expo app targets iOS and Android with **1:1 feature parity** with the web frontend. It uses the exact same GraphQL API as the web, sharing `.graphql` operation files from the `shared/` workspace package.

### Scope

- All accounting screens: Dashboard, Ledger, Invoices, Payroll, Inventory, Reconciliation, Reports.
- AI Copilot, Tax Filing, Billing.
- Org Settings, Access/Roles management.
- Chat: channels, topics, DMs (paid-tier feature).
- Authentication: Login, Register, OTP.

### Out of Scope

- Hocuspocus collaborative editing — mobile uses standard GraphQL mutations (no Yjs for Phase 1).
- M&A due diligence (enterprise-only, deferred to Phase 2).

---

## 2. Technology Stack

| Technology | Version | Purpose |
|---|---|---|
| Expo SDK | 52+ | App runtime |
| Expo Router | v3 | File-based navigation |
| `expo/ui` | latest | Design system components |
| React Native | 0.76+ | UI framework |
| TypeScript | 5.x, strict | Language |
| `react-relay` | 17+ | Data fetching |
| `relay-runtime` | 17+ | Relay store |
| `graphql-ws` | 5.x | WebSocket subscriptions |
| `expo-secure-store` | latest | Secure token storage |
| `expo-notifications` | latest | Push notifications |
| `expo-image-picker` | latest | Camera & gallery access |
| `expo-document-picker` | latest | File picker |
| `expo-localization` | latest | Device locale detection |
| `i18next` + `react-i18next` | latest | Internationalisation |
| `@shopify/flash-list` | latest | High-performance lists |
| `react-native-reanimated` | 3.x | Animations |

---

## 3. Repository Layout

```
mobile/
├── app/                          # Expo Router pages (file-based routing)
│   ├── (auth)/
│   │   ├── login.tsx
│   │   ├── register.tsx
│   │   └── otp.tsx
│   ├── (app)/
│   │   ├── (tabs)/
│   │   │   ├── dashboard.tsx
│   │   │   ├── ledger.tsx
│   │   │   ├── invoices.tsx
│   │   │   ├── payroll.tsx
│   │   │   ├── inventory.tsx
│   │   │   ├── reconciliation.tsx
│   │   │   └── reports.tsx
│   │   ├── copilot.tsx
│   │   ├── chat/
│   │   │   ├── index.tsx          # Channel/DM list
│   │   │   └── [channelId].tsx    # Message pane
│   │   ├── tax-filing.tsx
│   │   ├── billing.tsx
│   │   └── settings/
│   │       ├── index.tsx
│   │       ├── org.tsx
│   │       └── access.tsx
│   └── _layout.tsx
├── src/
│   ├── components/               # Reusable UI components
│   │   ├── skeletons/            # Per-screen skeleton loaders
│   │   └── chat/                 # Chat-specific components
│   ├── lib/
│   │   ├── relay/
│   │   │   ├── RelayEnvironment.ts
│   │   │   └── network.ts
│   │   ├── auth/
│   │   │   ├── tokenStore.ts     # expo-secure-store wrappers
│   │   │   └── useAuth.ts
│   │   └── i18n/
│   │       └── index.ts
│   └── types/                    # TypeScript types (supplemental)
├── __generated__/                # Relay compiler output
├── relay.config.js
├── app.json
├── babel.config.js
├── tsconfig.json
└── package.json
```

---

## 4. Relay Environment Setup

### Network Layer (`src/lib/relay/network.ts`)

```typescript
import { Network, Observable } from 'relay-runtime';
import { createClient } from 'graphql-ws';
import { getAccessToken, refreshAccessToken } from '../auth/tokenStore';

const API_URL = process.env.EXPO_PUBLIC_API_URL ?? 'https://api.ledgermind.app';

async function fetchFunction(request, variables) {
  const token = await getAccessToken();
  const response = await fetch(`${API_URL}/api/graphql`, {
    method: 'POST',
    headers: {
      'Content-Type': 'application/json',
      Authorization: `Bearer ${token}`,
    },
    body: JSON.stringify({ query: request.text, variables }),
  });

  if (response.status === 401) {
    // Attempt token refresh and retry once
    const newToken = await refreshAccessToken();
    if (!newToken) throw new Error('Session expired');
    return fetch(`${API_URL}/api/graphql`, {
      method: 'POST',
      headers: {
        'Content-Type': 'application/json',
        Authorization: `Bearer ${newToken}`,
      },
      body: JSON.stringify({ query: request.text, variables }),
    }).then(r => r.json());
  }

  return response.json();
}

const wsClient = createClient({
  url: `${API_URL.replace('https://', 'wss://')}/api/graphql`,
  connectionParams: async () => ({
    Authorization: `Bearer ${await getAccessToken()}`,
  }),
  shouldRetry: () => true,
  retryAttempts: Infinity,
  retryWait: (retries) => new Promise(resolve =>
    setTimeout(resolve, Math.min(1000 * 2 ** retries, 30_000))
  ),
});

function subscribeFunction(request, variables) {
  return Observable.create(sink => {
    const unsubscribe = wsClient.subscribe(
      { query: request.text, variables },
      sink
    );
    return unsubscribe;
  });
}

export const network = Network.create(fetchFunction, subscribeFunction);
```

### Relay Environment (`src/lib/relay/RelayEnvironment.ts`)

```typescript
import { Environment, RecordSource, Store } from 'relay-runtime';
import { network } from './network';

export const RelayEnvironment = new Environment({
  network,
  store: new Store(new RecordSource(), { gcReleaseBufferSize: 10 }),
});
```

### App Wrapper (`app/_layout.tsx`)

```tsx
import { RelayEnvironmentProvider } from 'react-relay';
import { RelayEnvironment } from '../src/lib/relay/RelayEnvironment';

export default function RootLayout() {
  return (
    <RelayEnvironmentProvider environment={RelayEnvironment}>
      <Slot />
    </RelayEnvironmentProvider>
  );
}
```

### Persisted Queries (Production)

In production builds, the Relay compiler generates a `persisted-queries.json` manifest. The `fetchFunction` sends `documentId` instead of `query` text:

```typescript
body: JSON.stringify({ documentId: request.id, variables }),
```

This requires `relay.config.js` to be configured with `persistConfig.url` or `persistConfig.file`.

---

## 5. Navigation Structure

The app uses Expo Router v3 file-based routing. Route groups:

### `(auth)` Group

Unauthenticated screens. Middleware redirects here if no valid token is found.

- `/login` — Email + password login
- `/register` — New org registration
- `/otp` — OTP verification (phone or email)

### `(app)/(tabs)` Group

Main tab bar (bottom navigation). Tabs:

| Tab | Icon | Screen |
|---|---|---|
| Dashboard | Home | `dashboard.tsx` |
| Ledger | Book | `ledger.tsx` |
| Invoices | File | `invoices.tsx` |
| Payroll | People | `payroll.tsx` |
| Inventory | Box | `inventory.tsx` |
| More | Ellipsis | Opens drawer with remaining screens |

### `(app)` Other Screens (stack navigation)

- `copilot` — AI Copilot
- `chat/index` — Chat channel/DM list
- `chat/[channelId]` — Message pane
- `tax-filing` — Tax Filing
- `billing` — Billing & subscription
- `settings/index` — User settings
- `settings/org` — Org settings
- `settings/access` — Access & roles
- `reports` — Reports (also accessible from "More")
- `reconciliation` — Bank reconciliation

### Protected Route Middleware

`app/(app)/_layout.tsx` checks for a valid access token on mount. If absent, it redirects to `/login`. Token expiry is handled by the Relay network layer (auto-refresh).

---

## 6. Secure Token Storage

All tokens are stored using `expo-secure-store` (AES-256 encrypted on-device). Never use `AsyncStorage` for sensitive data.

```typescript
// src/lib/auth/tokenStore.ts
import * as SecureStore from 'expo-secure-store';

const ACCESS_TOKEN_KEY = 'lm_access_token';
const REFRESH_TOKEN_KEY = 'lm_refresh_token';

export async function getAccessToken(): Promise<string | null> {
  return SecureStore.getItemAsync(ACCESS_TOKEN_KEY);
}

export async function setAccessToken(token: string): Promise<void> {
  await SecureStore.setItemAsync(ACCESS_TOKEN_KEY, token);
}

export async function getRefreshToken(): Promise<string | null> {
  return SecureStore.getItemAsync(REFRESH_TOKEN_KEY);
}

export async function setRefreshToken(token: string): Promise<void> {
  await SecureStore.setItemAsync(REFRESH_TOKEN_KEY, token);
}

export async function clearTokens(): Promise<void> {
  await Promise.all([
    SecureStore.deleteItemAsync(ACCESS_TOKEN_KEY),
    SecureStore.deleteItemAsync(REFRESH_TOKEN_KEY),
  ]);
}

export async function refreshAccessToken(): Promise<string | null> {
  const refreshToken = await getRefreshToken();
  if (!refreshToken) return null;
  const response = await fetch(`${API_URL}/api/v1/auth/refresh`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ refresh_token: refreshToken }),
  });
  if (!response.ok) { await clearTokens(); return null; }
  const { access_token } = await response.json();
  await setAccessToken(access_token);
  return access_token;
}
```

---

## 7. Expo UI Design System

The app uses `expo/ui` as the base component library. This is an experimental Expo-native design system that maps to platform-native controls where appropriate.

### Component Mapping

| Web Component | Mobile Equivalent |
|---|---|
| shadcn/ui `Card` | `expo/ui Card` |
| shadcn/ui `Button` | `expo/ui Button` |
| shadcn/ui `Input` | `expo/ui TextInput` |
| shadcn/ui `Skeleton` | `expo/ui Skeleton` |
| Custom `DataTable` | `@shopify/flash-list` + custom row |
| Recharts chart | Victory Native XL |

### Design Tokens

Mobile uses the same colour palette as the web (Tailwind-compatible tokens defined in `shared/design-tokens.json`).

### Platform-Specific Overrides

Use `Platform.select()` sparingly. Prefer `expo/ui` components that handle platform differences internally. Custom platform logic goes in `.ios.tsx` / `.android.tsx` files only when truly necessary.

---

## 8. i18n Integration

The app reuses locale JSON files from `shared/locales/` (Phase 4). During Phase 3, it bundles its own copy copied from `frontend/src/lib/i18n/locales/`.

```typescript
// src/lib/i18n/index.ts
import i18n from 'i18next';
import { initReactI18next } from 'react-i18next';
import * as Localization from 'expo-localization';
import en from '../../../shared/locales/en.json';
import es from '../../../shared/locales/es.json';
// ... other locales

i18n.use(initReactI18next).init({
  lng: Localization.getLocales()[0]?.languageCode ?? 'en',
  fallbackLng: 'en',
  resources: { en: { translation: en }, es: { translation: es } },
  interpolation: { escapeValue: false },
});

export default i18n;
```

---

## 9. File Picker & Attachment Upload

Chat attachment flow on mobile:

1. User taps the attachment icon in the chat composer.
2. A bottom sheet presents options: **Camera**, **Photo Library**, **Document**.
3. The appropriate Expo picker is launched (`expo-image-picker` or `expo-document-picker`).
4. The selected file is sent via `uploadAttachment` GraphQL mutation to get a presigned upload URL.
5. The app uploads the file directly to the presigned URL (multipart PUT).
6. The app calls `confirmAttachment` mutation.
7. The confirmed attachment ID is included in the subsequent `sendMessage` mutation.

```typescript
import * as ImagePicker from 'expo-image-picker';
import * as DocumentPicker from 'expo-document-picker';

async function pickAndUpload(type: 'image' | 'document') {
  let result;
  if (type === 'image') {
    result = await ImagePicker.launchImageLibraryAsync({
      mediaTypes: ImagePicker.MediaTypeOptions.All,
      quality: 0.8,
    });
  } else {
    result = await DocumentPicker.getDocumentAsync({ copyToCacheDirectory: true });
  }
  if (result.canceled) return null;
  // ... call uploadAttachment mutation, upload to presigned URL, confirm
}
```

---

## 10. Push Notifications

### Registration

On app launch (after successful login), the app requests notification permissions and registers the Expo push token:

```typescript
import * as Notifications from 'expo-notifications';

async function registerForPushNotifications(userId: string) {
  const { status } = await Notifications.requestPermissionsAsync();
  if (status !== 'granted') return;
  const token = (await Notifications.getExpoPushTokenAsync()).data;
  // Call GraphQL mutation
  commitMutation(RelayEnvironment, {
    mutation: RegisterPushTokenMutation,
    variables: { token, platform: Platform.OS },
  });
}
```

### Handling Incoming Notifications

```typescript
Notifications.addNotificationReceivedListener(notification => {
  // Update in-app unread badges via Relay store update
});

Notifications.addNotificationResponseReceivedListener(response => {
  const channelId = response.notification.request.content.data?.channelId;
  if (channelId) router.push(`/chat/${channelId}`);
});
```

### Notification Payload

Backend sends notifications with this payload:

```json
{
  "to": "<expo-push-token>",
  "title": "Jane Doe",
  "body": "Hey, can you check the Q1 reconciliation?",
  "data": {
    "type": "chat_message",
    "channelId": "<relay-id>",
    "messageId": "<relay-id>",
    "orgId": "<relay-id>"
  }
}
```

---

## 11. Screen Implementation Pattern

Every screen follows this exact pattern:

```tsx
// app/(app)/(tabs)/invoices.tsx

import { Suspense } from 'react';
import { ErrorBoundary } from 'react-error-boundary';
import { graphql, useLazyLoadQuery } from 'react-relay';
import { InvoiceListSkeleton } from '../../src/components/skeletons/InvoiceListSkeleton';
import { InvoiceList } from '../../src/components/InvoiceList';

const query = graphql`
  query InvoicesScreenQuery($orgId: ID!) {
    org(id: $orgId) {
      ...InvoiceList_org
    }
  }
`;

function InvoicesContent() {
  const { orgId } = useAuth();
  const data = useLazyLoadQuery(query, { orgId });
  return <InvoiceList org={data.org} />;
}

export default function InvoicesScreen() {
  return (
    <ErrorBoundary fallback={<ErrorScreen />}>
      <Suspense fallback={<InvoiceListSkeleton />}>
        <InvoicesContent />
      </Suspense>
    </ErrorBoundary>
  );
}
```

### Skeleton Components

Each screen has a dedicated skeleton in `src/components/skeletons/`. Skeletons use `expo/ui Skeleton` and approximate the actual layout. Example:

```tsx
// src/components/skeletons/InvoiceListSkeleton.tsx
import { Skeleton } from 'expo/ui';
import { View } from 'react-native';

export function InvoiceListSkeleton() {
  return (
    <View>
      {Array.from({ length: 6 }).map((_, i) => (
        <Skeleton key={i} width="100%" height={72} style={{ marginBottom: 8 }} />
      ))}
    </View>
  );
}
```

---

## 12. Chat on Mobile

Chat follows the same GraphQL operations as web. Mobile-specific implementation details:

### Message List

Use `@shopify/flash-list` with `inverted` prop for bottom-anchored scroll:

```tsx
<FlashList
  data={messages}
  inverted
  renderItem={({ item }) => <MessageRow message={item} />}
  estimatedItemSize={72}
  onEndReached={() => loadPrevious(20)}  // Load older messages
  onEndReachedThreshold={0.5}
/>
```

### Composer

```tsx
<View style={styles.composer}>
  <TextInput
    multiline
    placeholder="Message #general"
    value={draft}
    onChangeText={setDraft}
  />
  <AttachmentButton onPress={openAttachmentPicker} />
  <SendButton onPress={handleSend} disabled={!draft.trim()} />
</View>
```

### Real-Time Updates

Use `useSubscription` from `react-relay` for live message delivery:

```tsx
useSubscription(
  useMemo(() => ({
    subscription: MessageAddedSubscription,
    variables: { channelId },
    updater: (store, data) => {
      const newMessage = store.getRootField('messageAdded');
      const channel = store.get(channelId);
      const connection = ConnectionHandler.getConnection(channel, 'MessageList_messages');
      // Prepend the new message edge
    },
  }), [channelId])
);
```

---

## 13. Biometric Auth (Phase 2)

Biometric authentication is deferred to Phase 2. When implemented:

- Use `expo-local-authentication` to check device capability.
- Store a biometric-protected encryption key in `expo-secure-store`.
- On biometric success, decrypt and use the stored refresh token.
- Biometric auth replaces PIN/password for subsequent sessions (not for initial login).

---

## 14. Code Sharing Strategy

Shared code lives in `shared/` (Phase 4 workspace package):

| Shared Resource | Location | Used By |
|---|---|---|
| GraphQL operations | `shared/graphql/*.graphql` | `frontend/` + `mobile/` |
| Relay generated types | `shared/__generated__/` | `frontend/` + `mobile/` |
| Locale JSON | `shared/locales/*.json` | `frontend/` + `mobile/` |
| Design tokens | `shared/design-tokens.json` | `frontend/` + `mobile/` |

During Phase 3 (before Phase 4 shared package), the mobile app copies `.graphql` files from `frontend/src/` and runs its own Relay compiler.

### Fragment Reuse

Web and mobile use the **same fragment names** for shared data shapes. A fragment defined in `shared/graphql/fragments/Invoice_invoice.graphql` is imported by both `frontend/` and `mobile/` Relay compiler configs. This ensures type safety and avoids drift.

---

## 15. Building & Running

### Development

```bash
cd mobile
npm install
npx expo start
```

Press `i` for iOS simulator, `a` for Android emulator, or scan QR code with Expo Go.

### Relay Compiler

```bash
cd mobile
npx relay-compiler
```

Must be run after any `.graphql` file changes. CI runs this and fails if generated files are out of date.

### Environment Variables

Mobile uses `EXPO_PUBLIC_*` prefix for client-visible env vars (Expo convention):

```
EXPO_PUBLIC_API_URL=https://api.ledgermind.app
EXPO_PUBLIC_GRAPHQL_URL=https://api.ledgermind.app/api/graphql
```

### Production Build

```bash
npx eas build --platform all --profile production
```

Uses EAS Build (Expo Application Services). Configuration in `eas.json`.

### Testing

```bash
cd mobile
npx jest --watchAll=false
```

See [`testing.md`](./testing.md) for full test patterns.
