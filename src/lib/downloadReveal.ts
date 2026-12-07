export type DownloadRevealOutcome = "shown" | "cancelled" | "folderOpened";

export function downloadRevealStatus(outcome: DownloadRevealOutcome): string {
  switch (outcome) {
    case "shown": return "File shown in folder.";
    case "cancelled": return "Show in folder cancelled.";
    case "folderOpened": return "Folder opened. The file may not be selected.";
    default: throw new Error("Invalid reveal result");
  }
}

export function downloadRevealFailure(error: unknown, staleMessage: string): string {
  if (error === "missing") return "This download is no longer at its saved location. It may have been moved or deleted.";
  if (error === "stale") return staleMessage;
  return "Unable to show the download. Check that a file manager is available, then try again.";
}
