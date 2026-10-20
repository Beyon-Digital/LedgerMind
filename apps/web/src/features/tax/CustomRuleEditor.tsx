import { useId } from "react";
import { useQuery } from "@tanstack/react-query";
import type { TaxRuleComponent, TaxRuleDefinition } from "@finops/api-client";
import { Button, FormField, TextField } from "@finops/ui";
import { listBookAccounts, usePrimaryBook } from "../../lib/finance";
import { workspaceKeys } from "../../lib/query";
import { blankRule } from "./tax-model";

export function CustomRuleEditor({
  rules,
  onChange,
  tenant,
}: {
  rules: TaxRuleDefinition[];
  onChange: (rules: TaxRuleDefinition[]) => void;
  tenant: string;
}): React.JSX.Element {
  const id = useId();
  const book = usePrimaryBook();
  const accounts = useQuery({
    queryKey: [...workspaceKeys.tax(tenant), "rule-accounts", book.data],
    enabled: Boolean(book.data),
    queryFn: ({ signal }) => listBookAccounts(book.data!, { signal }),
  });
  const update = (index: number, patch: Partial<TaxRuleDefinition>) =>
    onChange(rules.map((rule, i) => (i === index ? { ...rule, ...patch } : rule)));
  const component = (index: number, part: number, patch: Partial<TaxRuleComponent>) => {
    const rule = rules[index];
    if (rule)
      update(index, {
        components: rule.components.map((value, i) =>
          i === part ? { ...value, ...patch } : value,
        ),
      });
  };
  return (
    <div className="lm-tax-custom">
      <p className="lm-tax-muted">
        Enter the rules your accountant has supplied. Percentages stay exact; each calculation
        remains a draft.
      </p>
      <datalist id={id + "-accounts"}>
        {(accounts.data ?? [])
          .filter((account) => account.is_active)
          .map((account) => (
            <option key={account.id} value={account.account_number}>
              {account.account_name}
            </option>
          ))}
      </datalist>
      {rules.map((rule, index) => (
        <section className="lm-tax-rule" key={index} aria-label={"Custom rule " + (index + 1)}>
          <div className="lm-tax-row">
            <h3>Rule {index + 1}</h3>
            {rules.length > 1 && (
              <Button
                variant="ghost"
                size="sm"
                aria-label={"Remove rule " + (index + 1)}
                onClick={() => onChange(rules.filter((_, i) => i !== index))}
              >
                Remove
              </Button>
            )}
          </div>
          <div className="lm-tax-fields">
            <FormField label="Rule code" htmlFor={id + "-code-" + index} required>
              <TextField
                id={id + "-code-" + index}
                size="md"
                value={rule.code}
                maxLength={31}
                placeholder="A unique code"
                onChange={(e) => update(index, { code: e.target.value })}
              />
            </FormField>
            <FormField label="Rule name" htmlFor={id + "-name-" + index} required>
              <TextField
                id={id + "-name-" + index}
                size="md"
                value={rule.name}
                maxLength={128}
                placeholder="A name you recognize"
                onChange={(e) => update(index, { name: e.target.value })}
              />
            </FormField>
          </div>
          {rule.components.map((part, partIndex) => {
            const prefix = id + "-" + index + "-" + partIndex;
            return (
              <div className="lm-tax-component" key={partIndex}>
                <div className="lm-tax-fields lm-tax-fields--three">
                  <FormField label="Component" htmlFor={prefix + "-label"} required>
                    <TextField
                      id={prefix + "-label"}
                      size="md"
                      value={part.name}
                      maxLength={64}
                      onChange={(e) => component(index, partIndex, { name: e.target.value })}
                    />
                  </FormField>
                  <FormField label="Rate (%)" htmlFor={prefix + "-rate"} required>
                    <TextField
                      id={prefix + "-rate"}
                      size="md"
                      inputMode="decimal"
                      value={part.rate}
                      placeholder="Exact percentage"
                      onChange={(e) => component(index, partIndex, { rate: e.target.value })}
                    />
                  </FormField>
                  <FormField label="Accounting account" htmlFor={prefix + "-account"} required>
                    <TextField
                      id={prefix + "-account"}
                      size="md"
                      list={id + "-accounts"}
                      value={part.account_number}
                      placeholder="Choose or enter account number"
                      onChange={(e) =>
                        component(index, partIndex, { account_number: e.target.value })
                      }
                    />
                  </FormField>
                </div>
                <div className="lm-tax-row">
                  <label className="lm-tax-check">
                    <input
                      type="checkbox"
                      checked={part.compound ?? false}
                      onChange={(e) => component(index, partIndex, { compound: e.target.checked })}
                    />
                    Apply this component after earlier tax components
                  </label>
                  {rule.components.length > 1 && (
                    <Button
                      variant="ghost"
                      size="sm"
                      aria-label={
                        "Remove component " + (partIndex + 1) + " from rule " + (index + 1)
                      }
                      onClick={() =>
                        update(index, {
                          components: rule.components.filter((_, i) => i !== partIndex),
                        })
                      }
                    >
                      Remove
                    </Button>
                  )}
                </div>
              </div>
            );
          })}
          <Button
            variant="secondary"
            size="sm"
            disabled={rule.components.length >= 32}
            onClick={() =>
              update(index, {
                components: [
                  ...rule.components,
                  { name: "", rate: "", account_number: "", compound: false },
                ],
              })
            }
          >
            Add component
          </Button>
          <details className="lm-tax-rule-options">
            <summary>Effective dates and price treatment</summary>
            <div className="lm-tax-fields">
              <FormField
                label="Rule starts"
                htmlFor={id + "-from-" + index}
                hint="Optional; the profile period still applies."
              >
                <TextField
                  id={id + "-from-" + index}
                  size="md"
                  type="date"
                  value={rule.effective_from ?? ""}
                  onChange={(e) => update(index, { effective_from: e.target.value || null })}
                />
              </FormField>
              <FormField label="Rule ends" htmlFor={id + "-to-" + index}>
                <TextField
                  id={id + "-to-" + index}
                  size="md"
                  type="date"
                  value={rule.effective_to ?? ""}
                  onChange={(e) => update(index, { effective_to: e.target.value || null })}
                />
              </FormField>
            </div>
            <label className="lm-tax-check">
              <input
                type="checkbox"
                checked={rule.inclusive}
                onChange={(e) => update(index, { inclusive: e.target.checked })}
              />
              Prices include this tax by default
            </label>
          </details>
        </section>
      ))}
      <Button
        variant="secondary"
        disabled={rules.length >= 64}
        onClick={() => onChange([...rules, blankRule()])}
      >
        Add another rule
      </Button>
    </div>
  );
}
