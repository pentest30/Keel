// The status of a run: an icon and Keel's word for it.
import {
  Ban,
  CircleCheck,
  CircleDashed,
  LoaderCircle,
  type LucideIcon,
  TriangleAlert,
} from "lucide-react";
import type { ReactElement } from "react";
import { Badge } from "@/components/ui/badge";
import { runsText } from "@/messages/runs";
import type { RunStatus } from "@/runs/types";

const ICONS: Readonly<Record<RunStatus, LucideIcon>> = {
  queued: CircleDashed,
  running: LoaderCircle,
  completed: CircleCheck,
  cancelled: Ban,
  failed: TriangleAlert,
  interrupted: TriangleAlert,
};

export function RunStatusBadge({ status }: { readonly status: RunStatus }): ReactElement {
  const Icon = ICONS[status];
  return (
    <Badge variant="outline" data-run-status={status}>
      <Icon aria-hidden="true" />
      <span>{runsText.statusOf[status]}</span>
    </Badge>
  );
}
