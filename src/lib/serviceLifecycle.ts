type Action = "performance" | "session" | "notifications" | "unreadBadge" | "backgroundFeatures" | "pausing" | "inactivity" | "reload";

type Description = {
  title: string;
  detail: string;
  action?: { id: Action; label: string };
};

export const lifecycleDescriptions = {
  notLoaded: { title: "Not loaded", detail: "Open this service to start its page." },
  hibernated: { title: "Hibernated", detail: "Opening this service will reopen the page." },
  suspended: { title: "Suspended", detail: "Opening this service will resume the same page." },
  visible: { title: "Visible", detail: "Tauridium only pauses services while their pages are hidden." },
  adaptiveLifecycleOff: {
    title: "Running in the background", detail: "Adaptive pausing is off for the current performance settings.",
    action: { id: "performance", label: "Review performance settings" },
  },
  sharedSession: {
    title: "Running in the background", detail: "This service shares its browser session. Pausing requires an isolated session.",
    action: { id: "session", label: "Review session settings" },
  },
  notifications: {
    title: "Running in the background", detail: "Desktop notifications are enabled. Tauridium keeps this service running so it can receive them.",
    action: { id: "notifications", label: "Review notification settings" },
  },
  unreadBadge: {
    title: "Running in the background", detail: "The unread badge needs the service to keep running to receive updates.",
    action: { id: "unreadBadge", label: "Review unread badge settings" },
  },
  backgroundFeatures: {
    title: "Running in the background", detail: "The media badge or wake-on-activity setting requires this service to keep running.",
    action: { id: "backgroundFeatures", label: "Review background settings" },
  },
  pausingOff: {
    title: "Running in the background", detail: "This service has not been allowed to pause.",
    action: { id: "pausing", label: "Review pausing setting" },
  },
  reloadRequired: {
    title: "Safety checks need a reload", detail: "Reload this service to start safety checks for the current settings.",
    action: { id: "reload", label: "Reload service" },
  },
  checkingSafety: { title: "Checking safety", detail: "Tauridium is checking whether this page can pause." },
  loadingPage: { title: "Waiting for the page", detail: "Tauridium waits for the page to finish loading before checking whether it can pause." },
  pendingRequests: { title: "Waiting for network requests", detail: "The page has unfinished requests. Tauridium waits for them before checking whether it can pause." },
  waitingForInactivity: {
    title: "Waiting for inactivity", detail: "The page is still within its configured idle period. Leave it in the background or adjust the delay.",
    action: { id: "inactivity", label: "Review inactivity delay" },
  },
  checkingBadge: { title: "Waiting for a badge check", detail: "Tauridium waits for the current badge check to finish before pausing the page." },
  downloadStarted: { title: "Protected", detail: "A download started on this page. Let it finish. Tauridium keeps this page awake until it is reopened." },
  backgroundNetwork: { title: "Protected", detail: "Tauridium observed network activity that could support sync, calls, or other ongoing work on this page." },
  backgroundWorker: { title: "Protected", detail: "Tauridium observed browser work that can continue in the background." },
  mediaActivity: { title: "Protected", detail: "Tauridium observed media or capture activity on this page." },
  pageChanged: { title: "Protected", detail: "The page moved outside the site approved for pausing." },
  safetyUnknown: { title: "Protected", detail: "Tauridium could not verify that this page was safe to pause, so it leaves it running." },
  suspendUnavailable: { title: "Protected", detail: "WebView2 could not complete the pause safely, so Tauridium keeps the page running." },
} satisfies Record<string, Description>;

export type LifecycleReason = keyof typeof lifecycleDescriptions;
export type LifecycleAction = Action;
export type ServiceLifecycleExplanation = { current: LifecycleReason; lastBackground: LifecycleReason | null };

export function describeLifecycle(reason: LifecycleReason): Description {
  return lifecycleDescriptions[reason];
}
