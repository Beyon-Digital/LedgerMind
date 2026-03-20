import { render, screen } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { describe, it, expect } from "vitest";
import { LoginPage } from "@/pages/LoginPage";

describe("LoginPage", () => {
  it("renders the email input field", () => {
    const { container } = render(
      <MemoryRouter>
        <LoginPage />
      </MemoryRouter>,
    );
    expect(container.querySelector('input[type="email"]')).toBeInTheDocument();
  });

  it("renders the password input field", () => {
    const { container } = render(
      <MemoryRouter>
        <LoginPage />
      </MemoryRouter>,
    );
    expect(container.querySelector('input[type="password"]')).toBeInTheDocument();
  });

  it("renders the Sign In button", () => {
    render(
      <MemoryRouter>
        <LoginPage />
      </MemoryRouter>,
    );
    expect(screen.getByRole("button", { name: /sign in/i })).toBeInTheDocument();
  });

  it("renders the LedgerMind heading", () => {
    render(
      <MemoryRouter>
        <LoginPage />
      </MemoryRouter>,
    );
    expect(screen.getByText("LedgerMind")).toBeInTheDocument();
  });
});
