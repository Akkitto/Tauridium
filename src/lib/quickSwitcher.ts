import type { Service, Workspace } from "./api";
import { serviceLabel } from "./ui";

export type QuickServiceResult = {
  kind: "service";
  id: string;
  label: string;
  workspaceId: string | null;
  workspaceLabel?: string;
};

export type QuickSwitcherItem = QuickServiceResult | {
  kind: "workspace";
  id: string;
  label: string;
};

export function quickServiceResults(
  services: readonly Service[],
  workspaces: readonly Workspace[],
  activeWorkspace: string | null,
  allWorkspaces: boolean,
  query: string,
): QuickServiceResult[] {
  const members = new Set(workspaces.find((workspace) => workspace.id === activeWorkspace)?.services);
  const search = query.trim().toLowerCase();
  const matches = services.filter((service) => service.isEnabled !== false
    && (allWorkspaces || activeWorkspace === null || members.has(service.id))
    && (!search || (serviceLabel(service) + " " + service.recipeId).toLowerCase().includes(search)));

  if (!allWorkspaces) {
    return matches.map((service) => ({
      kind: "service", id: service.id, label: serviceLabel(service), workspaceId: activeWorkspace,
    }));
  }

  const matchingIds = new Set(matches.map((service) => service.id));
  const memberships = new Map<string, Workspace[]>();
  for (const workspace of workspaces) {
    for (const id of new Set(workspace.services)) {
      if (!matchingIds.has(id)) continue;
      const list = memberships.get(id);
      if (list) list.push(workspace);
      else memberships.set(id, [workspace]);
    }
  }

  return matches.flatMap((service): QuickServiceResult[] => {
    const label = serviceLabel(service);
    const membershipsForService = memberships.get(service.id);
    if (!membershipsForService) {
      return [{ kind: "service", id: service.id, label, workspaceId: null, workspaceLabel: "All services" }];
    }
    return membershipsForService.map((workspace) => ({
      kind: "service", id: service.id, label, workspaceId: workspace.id, workspaceLabel: workspace.name,
    }));
  });
}
