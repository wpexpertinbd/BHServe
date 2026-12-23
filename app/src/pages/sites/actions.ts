import { useMemo } from "react";
import { useStore } from "../../store";
import { makeSiteActions } from "./siteActions.ts";

export function useSiteActions() {
  const { reload, latest, control, runUser, runCapturing, setError } = useStore();
  return useMemo(() => makeSiteActions({ reload, latest, control, runUser, runCapturing, setError }),
    [reload, latest, control, runUser, runCapturing, setError]);
}
