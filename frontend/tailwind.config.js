/** @type {import('tailwindcss').Config} */
export default {
  content: ["./index.html", "./src/**/*.{ts,tsx}"],
  theme: {
    extend: {
      colors: {
        "ledger-green": "#16a34a",
        "ledger-red": "#dc2626",
        "debit-blue": "#2563eb",
        "credit-purple": "#7c3aed",
      },
    },
  },
  plugins: [],
};
