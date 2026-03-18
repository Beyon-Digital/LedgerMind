import { useState } from "react";
import { clsx } from "clsx";
import { Check, ChevronRight, Building2, Globe, Landmark, BookOpen, CreditCard } from "lucide-react";

const steps = [
  { id: 1, title: "Business Type", icon: Building2, description: "What kind of business do you run?" },
  { id: 2, title: "Country", icon: Globe, description: "Where is your business registered?" },
  { id: 3, title: "Bank Connect", icon: Landmark, description: "Connect your bank accounts" },
  { id: 4, title: "Chart of Accounts", icon: BookOpen, description: "Set up your accounts structure" },
  { id: 5, title: "First Transaction", icon: CreditCard, description: "Record your first transaction" },
];

const businessTypes = ["Sole Trader", "Partnership", "Company (Pty Ltd)", "Trust", "Non-Profit"];
const countries = ["United States", "United Kingdom", "Australia", "India", "European Union"];

export function GuidedOnboarding() {
  const [currentStep, setCurrentStep] = useState(1);
  const [businessType, setBusinessType] = useState("");
  const [country, setCountry] = useState("");

  return (
    <div className="mx-auto max-w-2xl">
      {/* Step indicators */}
      <div className="mb-8 flex items-center justify-between">
        {steps.map((step, i) => {
          const Icon = step.icon;
          const completed = step.id < currentStep;
          const active = step.id === currentStep;
          return (
            <div key={step.id} className="flex items-center">
              <div
                className={clsx(
                  "flex h-10 w-10 items-center justify-center rounded-full text-sm font-medium",
                  completed ? "bg-ledger-green text-white" : active ? "bg-debit-blue text-white" : "bg-gray-200 text-gray-500",
                )}
              >
                {completed ? <Check className="h-5 w-5" /> : <Icon className="h-5 w-5" />}
              </div>
              {i < steps.length - 1 && (
                <div className={clsx("mx-2 h-0.5 w-8", completed ? "bg-ledger-green" : "bg-gray-200")} />
              )}
            </div>
          );
        })}
      </div>

      {/* Step content */}
      <div className="rounded-xl border border-gray-200 bg-white p-6 shadow-sm">
        <h2 className="text-xl font-semibold text-gray-900">{steps[currentStep - 1].title}</h2>
        <p className="mt-1 text-sm text-gray-500">{steps[currentStep - 1].description}</p>

        <div className="mt-6 space-y-3">
          {currentStep === 1 && businessTypes.map((bt) => (
            <button
              key={bt}
              onClick={() => setBusinessType(bt)}
              className={clsx(
                "block w-full rounded-lg border px-4 py-3 text-left text-sm transition-colors",
                businessType === bt ? "border-debit-blue bg-debit-blue/5 text-debit-blue" : "border-gray-200 hover:bg-gray-50",
              )}
            >
              {bt}
            </button>
          ))}
          {currentStep === 2 && countries.map((c) => (
            <button
              key={c}
              onClick={() => setCountry(c)}
              className={clsx(
                "block w-full rounded-lg border px-4 py-3 text-left text-sm transition-colors",
                country === c ? "border-debit-blue bg-debit-blue/5 text-debit-blue" : "border-gray-200 hover:bg-gray-50",
              )}
            >
              {c}
            </button>
          ))}
          {currentStep === 3 && (
            <div className="text-center py-8">
              <Landmark className="mx-auto h-12 w-12 text-gray-300" />
              <p className="mt-3 text-sm text-gray-500">Connect your bank via Plaid to import transactions automatically.</p>
              <button className="mt-4 rounded-lg bg-debit-blue px-6 py-2 text-sm font-medium text-white hover:bg-debit-blue/90">
                Connect Bank Account
              </button>
            </div>
          )}
          {currentStep === 4 && (
            <div className="text-center py-8">
              <BookOpen className="mx-auto h-12 w-12 text-gray-300" />
              <p className="mt-3 text-sm text-gray-500">We'll set up a standard chart of accounts based on your business type and country.</p>
              <button className="mt-4 rounded-lg bg-ledger-green px-6 py-2 text-sm font-medium text-white hover:bg-ledger-green/90">
                Generate Chart of Accounts
              </button>
            </div>
          )}
          {currentStep === 5 && (
            <div className="text-center py-8">
              <CreditCard className="mx-auto h-12 w-12 text-gray-300" />
              <p className="mt-3 text-sm text-gray-500">Record your first transaction or let the AI Copilot import from your bank.</p>
              <button className="mt-4 rounded-lg bg-credit-purple px-6 py-2 text-sm font-medium text-white hover:bg-credit-purple/90">
                Let AI Import Transactions
              </button>
            </div>
          )}
        </div>

        <div className="mt-6 flex justify-between">
          <button
            onClick={() => setCurrentStep((s) => Math.max(1, s - 1))}
            disabled={currentStep === 1}
            className="rounded-lg border border-gray-300 px-4 py-2 text-sm font-medium text-gray-700 hover:bg-gray-50 disabled:opacity-50"
          >
            Back
          </button>
          <button
            onClick={() => setCurrentStep((s) => Math.min(5, s + 1))}
            disabled={currentStep === 5}
            className="flex items-center gap-1 rounded-lg bg-debit-blue px-4 py-2 text-sm font-medium text-white hover:bg-debit-blue/90 disabled:opacity-50"
          >
            Next <ChevronRight className="h-4 w-4" />
          </button>
        </div>
      </div>
    </div>
  );
}
