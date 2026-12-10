import { describe, expect, it } from "vitest";
import type { Service, Workspace } from "./api";
import { quickServiceResults } from "./quickSwitcher";

function service(id: string, name: string, isEnabled = true): Service {
  return { id, name, isEnabled, recipeId: "custom-website", iconUrl: null, order: 0 };
}

function workspace(id: string, name: string, services: string[]): Workspace {
  return { id, name, services, order: 0, userId: 1 };
}

const services = [
  service("work-github", "GitHub"),
  service("personal-github", "GitHub"),
  service("shared", "Shared"),
  service("unassigned", "Unassigned"),
  service("disabled", "Disabled", false),
];
const workspaces = [
  workspace("work", "Work", ["work-github", "shared", "shared", "disabled", "removed"]),
  workspace("personal", "Personal", ["personal-github", "shared"]),
];

describe("Quick Service Switcher scope", () => {
  it("keeps the query and search results in the current workspace by default", () => {
    expect(quickServiceResults(services, workspaces, "work", false, " GITHUB ").map(({ id }) => id))
      .toEqual(["work-github"]);
    expect(quickServiceResults(services, workspaces, "work", false, " CUSTOM-WEBSITE ").map(({ id }) => id))
      .toEqual(["work-github", "shared"]);
  });

  it("distinguishes services with the same name by their target workspace", () => {
    expect(quickServiceResults(services, workspaces, "work", true, "GitHub")).toEqual([
      { kind: "service", id: "work-github", label: "GitHub", workspaceId: "work", workspaceLabel: "Work" },
      { kind: "service", id: "personal-github", label: "GitHub", workspaceId: "personal", workspaceLabel: "Personal" },
    ]);
  });

  it("returns one choice per membership and one All services choice for unassigned services", () => {
    expect(quickServiceResults(services, workspaces, "work", true, "").slice(2)
      .map(({ id, workspaceId, workspaceLabel }) => [id, workspaceId, workspaceLabel])).toEqual([
      ["shared", "work", "Work"],
      ["shared", "personal", "Personal"],
      ["unassigned", null, "All services"],
    ]);
  });

  it("preserves the ungrouped All services picker and has no duplicates without workspace scope", () => {
    expect(quickServiceResults(services, workspaces, null, false, "").map(({ id, workspaceId }) => [id, workspaceId]))
      .toEqual([["work-github", null], ["personal-github", null], ["shared", null], ["unassigned", null]]);
  });
});
