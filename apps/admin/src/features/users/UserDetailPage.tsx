import { useState } from "react";

import { Button } from "@astryxdesign/core/Button";
import { Icon } from "@astryxdesign/core/Icon";
import { Link } from "@astryxdesign/core/Link";
import { MetadataList, MetadataListItem } from "@astryxdesign/core/MetadataList";
import { VStack } from "@astryxdesign/core/Stack";
import { Text } from "@astryxdesign/core/Text";
import { Activity, Building2, CalendarDays, Hash, UserCheck, UserX } from "lucide-react";

import { ActionDialog } from "@/components/ActionDialog";
import { DataTable } from "@/components/DataTable";
import { EmptyBlock, ErrorNotice, PanelSkeleton } from "@/components/Feedback";
import { PageHeader } from "@/components/PageHeader";
import { StatusBadge } from "@/components/StatusBadge";
import { NameCell, SectionTitle } from "@/components/Visual";
import { useTouchSize } from "@/lib/breakpoint";
import { formatDateTime } from "@/lib/format";
import { useUser, useUserStatusChange } from "@/lib/queries";
import type { UserDetail } from "@/lib/types";

import { RoleBadge } from "./RoleBadge";
import { UserCreditsSection } from "./UserCredits";
import { userName } from "./UsersPage";

export function UserDetailPage({ id }: { id: string }) {
  const query = useUser(id);
  return (
    <VStack gap={6}>
      {query.isPending ? (
        <div role="status" aria-label="Loading user" aria-busy="true">
          <PageHeader title="User" back={{ href: "/users", label: "Users" }} />
          <PanelSkeleton lines={4} />
        </div>
      ) : query.isError ? (
        <>
          <PageHeader title="User" back={{ href: "/users", label: "Users" }} />
          <ErrorNotice
            error={query.error}
            title="Could not load this user"
            onRetry={() => void query.refetch()}
          />
        </>
      ) : (
        <UserDetailBody user={query.data} />
      )}
    </VStack>
  );
}

function UserDetailBody({ user }: { user: UserDetail }) {
  const touch = useTouchSize();
  const [dialog, setDialog] = useState<"activate" | "deactivate" | null>(null);
  const statusChange = useUserStatusChange(user.id);
  const closeDialog = () => {
    statusChange.reset();
    setDialog(null);
  };

  return (
    <VStack gap={8}>
      <PageHeader
        title={userName(user)}
        description={user.email}
        back={{ href: "/users", label: "Users" }}
        actions={
          user.is_active ? (
            <Button
              label="Deactivate user"
              variant="secondary"
              size={touch}
              icon={<UserX aria-hidden="true" />}
              onClick={() => setDialog("deactivate")}
            />
          ) : (
            <Button
              label="Activate user"
              variant="primary"
              size={touch}
              icon={<UserCheck aria-hidden="true" />}
              onClick={() => setDialog("activate")}
            />
          )
        }
      />
      <MetadataList
        label={{ position: "top" }}
        columns={touch === "lg" ? "single" : "multi"}
        aria-label="User details"
      >
        <MetadataListItem label="Status" icon={<Icon icon={Activity} size="sm" />}>
          {<StatusBadge status={user.is_active ? "ACTIVE" : "INACTIVE"} />}
        </MetadataListItem>
        <MetadataListItem label="Tenants" icon={<Icon icon={Building2} size="sm" />}>
          {String(user.tenant_count)}
        </MetadataListItem>
        <MetadataListItem label="Created" icon={<Icon icon={CalendarDays} size="sm" />}>
          {formatDateTime(user.created_at)}
        </MetadataListItem>
        <MetadataListItem label="User ID" icon={<Icon icon={Hash} size="sm" />}>
          {<Text type="code">{user.id}</Text>}
        </MetadataListItem>
      </MetadataList>

      <UserCreditsSection userId={user.id} userLabel={userName(user)} />

      <VStack gap={3} as="section" aria-labelledby="user-memberships-heading">
        <SectionTitle icon={Building2} id="user-memberships-heading">
          Memberships
        </SectionTitle>
        {user.memberships.length === 0 ? (
          <EmptyBlock
            title="This user belongs to no tenants."
            icon={<Building2 aria-hidden="true" />}
          />
        ) : (
          <DataTable
            label="User memberships"
            rows={user.memberships}
            getRowId={(membership) => membership.tenant_id}
            getRowHref={(membership) => `/tenants/${encodeURIComponent(membership.tenant_id)}`}
            isPending={false}
            error={null}
            onRetry={() => undefined}
            empty={{ title: "This user belongs to no tenants." }}
            columns={[
              {
                key: "tenant_name",
                header: "Tenant",
                card: "title",
                render: (membership) => (
                  <NameCell name={membership.tenant_name}>
                    <Link
                      href={`/tenants/${encodeURIComponent(membership.tenant_id)}`}
                      color="accent"
                    >
                      {membership.tenant_name}
                    </Link>
                  </NameCell>
                ),
                cardRender: (membership) => (
                  <NameCell name={membership.tenant_name}>
                    <Text weight="medium">{membership.tenant_name}</Text>
                  </NameCell>
                ),
              },
              {
                key: "role",
                header: "Role",
                render: (membership) => <RoleBadge role={membership.role} />,
              },
              {
                key: "granted_scopes",
                header: "Scopes",
                render: (membership) => (
                  <Text type="supporting">
                    {membership.granted_scopes.length > 0
                      ? membership.granted_scopes.join(", ")
                      : "Role defaults"}
                  </Text>
                ),
              },
            ]}
          />
        )}
      </VStack>

      {dialog ? (
        <ActionDialog
          title={dialog === "deactivate" ? "Deactivate user" : "Activate user"}
          description={
            dialog === "deactivate"
              ? `${userName(user)} will no longer be able to sign in. Tenant memberships are kept.`
              : `${userName(user)} will be able to sign in again.`
          }
          confirmLabel={dialog === "deactivate" ? "Deactivate user" : "Activate user"}
          destructive={dialog === "deactivate"}
          requireReason
          isPending={statusChange.isPending}
          error={statusChange.error}
          onClose={closeDialog}
          onConfirm={(reason) =>
            statusChange.mutate({ action: dialog, reason }, { onSuccess: closeDialog })
          }
        />
      ) : null}
    </VStack>
  );
}
