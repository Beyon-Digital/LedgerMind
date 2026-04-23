import { describe, it, expect, vi } from 'vitest';
import { render, screen } from '@testing-library/react';
import { MemoryRouter } from 'react-router-dom';
import { ChatPage } from '../pages/ChatPage';

// Mock react-error-boundary to render children directly in tests
vi.mock('react-error-boundary', () => ({
  ErrorBoundary: ({ children }: any) => children,
}));

describe('ChatPage', () => {
  it('renders without crashing', () => {
    render(
      <MemoryRouter>
        <ChatPage />
      </MemoryRouter>
    );
    expect(screen.getByText('Chat')).toBeDefined();
  });

  it('shows channel list', () => {
    render(
      <MemoryRouter>
        <ChatPage />
      </MemoryRouter>
    );
    expect(screen.getAllByText('# general').length).toBeGreaterThan(0);
  });

  it('shows message input', () => {
    render(
      <MemoryRouter>
        <ChatPage />
      </MemoryRouter>
    );
    expect(screen.getByPlaceholderText('Message #general')).toBeDefined();
  });
});
