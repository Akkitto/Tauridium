import { beforeEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({
  invoke: vi.fn(),
}));

vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));

import {
  getServiceLifecycle,
  preloadService,
  showService,
  startLocalSession,
  type Service,
} from "./api";

describe("startLocalSession", () => {
  beforeEach(() => {
    mocks.invoke.mockReset();
  });

  it("starts accountless mode without server credentials", async () => {
    mocks.invoke.mockResolvedValue({
      email: "local@tauridium.invalid",
      firstname: "Local",
      lastname: "",
      id: "local",
      local: true,
    });

    await expect(startLocalSession()).resolves.toMatchObject({ local: true });
    expect(mocks.invoke).toHaveBeenCalledOnce();
    expect(mocks.invoke).toHaveBeenCalledWith("start_local_session");
  });
});

describe("service view commands", () => {
  beforeEach(() => {
    mocks.invoke.mockReset();
    mocks.invoke.mockResolvedValue(undefined);
  });

  const service: Service = {
    id: "00112233-4455-6677-8899-aabbccddeeff",
    name: "Example",
    recipeId: "example",
    iconUrl: null,
    isEnabled: true,
    customUrl: "https://example.test",
    team: "acme",
    userAgentPref: "custom-agent",
    isDarkModeEnabled: true,
    darkReaderBrightness: 95,
    darkReaderContrast: 90,
    darkReaderSepia: 5,
  };

  it.each([
    ["show_service", showService],
    ["preload_service", preloadService],
  ])("passes %s a single typed request payload", async (command, call) => {
    await call(service);

    expect(mocks.invoke).toHaveBeenCalledOnce();
    expect(mocks.invoke).toHaveBeenCalledWith(command, {
      request: {
        serviceId: service.id,
        recipeId: service.recipeId,
        customUrl: service.customUrl,
        team: service.team,
        userAgentPref: service.userAgentPref,
        openLinksExternally: false,
        workspaceId: null,
        dark: {
          enabled: true,
          brightness: 95,
          contrast: 90,
          sepia: 5,
        },
      },
    });
  });


  it("requests lifecycle details using only the service ID", async () => {
    const explanation = { current: "visible", lastBackground: "waitingForInactivity" };
    mocks.invoke.mockResolvedValue(explanation);
    await expect(getServiceLifecycle(service.id)).resolves.toEqual(explanation);
    expect(mocks.invoke).toHaveBeenCalledExactlyOnceWith("get_service_lifecycle", { serviceId: service.id });
  });

  it("forwards the per-service external-link preference", async () => {
    await showService({ ...service, trapLinkClicks: true });

    expect(mocks.invoke).toHaveBeenCalledOnce();
    expect(mocks.invoke).toHaveBeenCalledWith("show_service", {
      request: expect.objectContaining({
        serviceId: service.id,
        openLinksExternally: true,
      }),
    });
  });

  it("passes an explicit workspace context to show_service", async () => {
    await showService(service, "workspace-123");

    expect(mocks.invoke).toHaveBeenCalledOnce();
    expect(mocks.invoke).toHaveBeenCalledWith("show_service", {
      request: expect.objectContaining({
        serviceId: service.id,
        workspaceId: "workspace-123",
      }),
    });
  });
});

describe("local recipe commands", () => {
  beforeEach(() => {
    mocks.invoke.mockReset();
    mocks.invoke.mockResolvedValue(undefined);
  });

  it("creates a custom website atomically in the backend", async () => {
    const { createCustomWebsiteService } = await import("./api");
    await createCustomWebsiteService("Example", "https://example.com");
    expect(mocks.invoke).toHaveBeenCalledWith("create_custom_website_service", {
      name: "Example",
      url: "https://example.com",
    });
  });

  it("reads recipe storage and persists creator drafts", async () => {
    const { getRecipeStorageInfo, saveCustomRecipe } = await import("./api");
    await getRecipeStorageInfo();
    expect(mocks.invoke).toHaveBeenCalledWith("get_recipe_storage_info");
    mocks.invoke.mockClear();
    const draft = {
      id: "my-ai",
      name: "My AI",
      serviceUrl: "https://example.com",
      description: "test",
      hasCustomUrl: false,
      hasTeamId: false,
      iconSvg: "",
      webviewJs: "",
    };
    await saveCustomRecipe(draft);
    expect(mocks.invoke).toHaveBeenCalledWith("save_custom_recipe", { draft });
  });

  it("imports an existing recipe path", async () => {
    const { importCustomRecipe } = await import("./api");
    await importCustomRecipe("C:\\Recipes\\my-ai\\package.json");
    expect(mocks.invoke).toHaveBeenCalledWith("import_custom_recipe", {
      path: "C:\\Recipes\\my-ai\\package.json",
      trustedCode: false,
    });
  });

  it("forwards explicitly confirmed recipe trust", async () => {
    const { importCustomRecipe } = await import("./api");
    await importCustomRecipe("reviewed/package.json", true);
    expect(mocks.invoke).toHaveBeenCalledWith("import_custom_recipe", {
      path: "reviewed/package.json",
      trustedCode: true,
    });
  });
});

describe("backup commands", () => {
  beforeEach(() => {
    mocks.invoke.mockReset();
    mocks.invoke.mockResolvedValue(undefined);
  });

  it("exports a backup to the selected path", async () => {
    const { exportBackup } = await import("./api");
    await exportBackup("C:\\Backups\\tauridium-backup.json");
    expect(mocks.invoke).toHaveBeenCalledWith("export_backup", {
      path: "C:\\Backups\\tauridium-backup.json",
    });
  });

  it("restores a backup from the selected path", async () => {
    const { restoreBackup } = await import("./api");
    await restoreBackup("/home/example/tauridium-backup.json");
    expect(mocks.invoke).toHaveBeenCalledWith("restore_backup", {
      path: "/home/example/tauridium-backup.json",
    });
  });

  it("creates an automatic backup in the app-managed backup directory", async () => {
    const { createAutomaticBackup } = await import("./api");
    await createAutomaticBackup("tauridium-auto-backup-2026-08-19-001122-037.json");
    expect(mocks.invoke).toHaveBeenCalledWith("create_automatic_backup", {
      filename: "tauridium-auto-backup-2026-08-19-001122-037.json",
    });
  });
});

describe("external links", () => {
  beforeEach(() => {
    mocks.invoke.mockReset();
    mocks.invoke.mockResolvedValue(undefined);
  });

  it("opens project links through the native default-browser command", async () => {
    const { openExternalUrl } = await import("./api");
    await openExternalUrl("https://github.com/Akkitto/Tauridium");
    expect(mocks.invoke).toHaveBeenCalledWith("open_external_url", {
      url: "https://github.com/Akkitto/Tauridium",
    });
  });
});

describe("service icon cache commands", () => {
  beforeEach(() => {
    mocks.invoke.mockReset();
    mocks.invoke.mockResolvedValue(undefined);
  });

  it("copies a persistent cached icon when duplicating a service", async () => {
    const { copyServiceIconCache } = await import("./api");
    await copyServiceIconCache("source-service", "duplicate-service");
    expect(mocks.invoke).toHaveBeenCalledWith("copy_service_icon_cache", {
      sourceServiceId: "source-service",
      targetServiceId: "duplicate-service",
    });
  });

  it("fetches and caches a custom service icon source URL", async () => {
    const { fetchServiceIconUrl } = await import("./api");
    await fetchServiceIconUrl("service-123", "https://example.com/icon.svg");
    expect(mocks.invoke).toHaveBeenCalledWith("fetch_service_icon_url", {
      serviceId: "service-123",
      url: "https://example.com/icon.svg",
    });
  });
});


describe("service export commands", () => {
  beforeEach(() => {
    mocks.invoke.mockReset();
    mocks.invoke.mockResolvedValue(undefined);
  });

  it("exports the selected service subset with the local-recipe policy", async () => {
    const { exportServiceBundle } = await import("./api");
    const service = {
      id: "service-123",
      name: "Example",
      recipeId: "example",
      iconUrl: null,
      isEnabled: true,
    };
    await exportServiceBundle("/tmp/services.zip", {
      services: [service],
      includeAllPersonalRecipes: true,
      includeSensitiveRecipeScripts: false,
    });
    expect(mocks.invoke).toHaveBeenCalledWith("export_service_bundle", {
      path: "/tmp/services.zip",
      request: {
        services: [service],
        includeAllPersonalRecipes: true,
        includeSensitiveRecipeScripts: false,
      },
    });
  });
});


describe("audit log commands", () => {
  beforeEach(() => {
    mocks.invoke.mockReset();
    mocks.invoke.mockResolvedValue(undefined);
  });

  it("loads a bounded audit page with an opaque cursor", async () => {
    const { getAuditLogPage } = await import("./api");
    await getAuditLogPage("opaque-cursor", 100);
    expect(mocks.invoke).toHaveBeenCalledWith("get_audit_log_page", {
      cursor: "opaque-cursor",
      limit: 100,
    });
  });
});

describe("service unread badge preferences", () => {
  beforeEach(() => {
    mocks.invoke.mockReset();
    mocks.invoke.mockResolvedValue(undefined);
  });

  it.each([undefined, false, true])("forwards indirect badge preference %s explicitly", async (indirect) => {
    const { setServiceFlags } = await import("./api");
    const service: Service = { id: "badge-test", name: "Badge test", recipeId: "discord",
      iconUrl: null, isEnabled: true, isIndirectMessageBadgeEnabled: indirect };
    await setServiceFlags(service);
    expect(mocks.invoke).toHaveBeenCalledWith("set_service_flags", {
      request: {
        serviceId: "badge-test", notif: true, muted: false, badge: true,
        indirectBadge: indirect === true,
        hibernation: false,
        backgroundRequired: false,
      },
    });
  });
});


describe("isolated title-bar commands", () => {
  beforeEach(() => { mocks.invoke.mockReset(); mocks.invoke.mockResolvedValue(undefined); });
  it("reads only the presentation snapshot", async () => {
    const { getWindowChrome } = await import("./api");
    await getWindowChrome();
    expect(mocks.invoke).toHaveBeenCalledWith("get_window_chrome");
  });
  it("opens a fixed native submenu at its logical anchor", async () => {
    const { openWindowMenu } = await import("./api");
    await openWindowMenu(4, 200);
    expect(mocks.invoke).toHaveBeenCalledWith("open_window_menu", { index: 4, x: 200 });
  });
  it("can return keyboard focus without a service or arbitrary window target", async () => {
    const { focusWindowContent } = await import("./api");
    await focusWindowContent();
    expect(mocks.invoke).toHaveBeenCalledWith("focus_window_content");
  });
});

describe("Recent downloads retention", () => {
  beforeEach(() => mocks.invoke.mockReset());

  it("uses a boolean preference and returns a snapshot with session groups", async () => {
    const { getRecentDownloads, setRecentDownloadRetention } = await import("./api");
    const result = {
      items: [{ id: 1, filename: "fixture.txt", canShowInFolder: true, earlierSession: true }],
      keepBetweenSessions: true,
      retentionAvailable: true,
      storageProblem: false,
    };
    mocks.invoke.mockResolvedValue(result);

    await expect(setRecentDownloadRetention(true)).resolves.toEqual(result);
    expect(mocks.invoke).toHaveBeenLastCalledWith("set_recent_download_retention", { keepBetweenSessions: true });
    await expect(getRecentDownloads()).resolves.toEqual(result);
    expect(mocks.invoke).toHaveBeenLastCalledWith("get_recent_downloads");
  });
});

describe("Support information IPC boundary", () => {
  beforeEach(() => mocks.invoke.mockReset());

  it("requests only the native allowlisted report", async () => {
    const { getSupportInformation } = await import("./api");
    mocks.invoke.mockResolvedValue("synthetic support report");
    await expect(getSupportInformation()).resolves.toBe("synthetic support report");
    expect(mocks.invoke).toHaveBeenCalledExactlyOnceWith("get_support_information");
  });

  it("copies native-generated information without sending arbitrary text or reading the clipboard", async () => {
    const { copySupportInformation } = await import("./api");
    mocks.invoke.mockResolvedValue("synthetic copied report");
    await expect(copySupportInformation()).resolves.toBe("synthetic copied report");
    expect(mocks.invoke).toHaveBeenCalledExactlyOnceWith("copy_support_information");
  });
});
