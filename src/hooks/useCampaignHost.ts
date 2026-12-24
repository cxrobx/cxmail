import { useEffect, useState } from "react";
import { api } from "@/lib/tauri";
import type { CampaignHost } from "@/types/campaigns";

const HERE: CampaignHost = { remote: false, name: "" };

/** Whether campaigns run on another Mac. That Mac keeps the actions it alone can do. */
export function useCampaignHost(): CampaignHost {
  const [host, setHost] = useState(HERE);
  useEffect(() => {
    let live = true;
    // A damaged setting fails every campaign call with its own message.
    Promise.resolve(api.campaigns.host()).then((h) => { if (live && h) setHost(h); }).catch(() => {});
    return () => { live = false; };
  }, []);
  return host;
}
