import { History } from "lucide-react";
import { ComingSoon } from "@/components/panel/coming-soon";

export default function Page() {
  return (
    <ComingSoon
      title="Restore"
      description="Recover from your S3 backups."
      icon={History}
      features={['Scan buckets for panel backups', 'Timeline of restore points', 'Point-in-time recovery', 'Single database restore', 'Auto-install matching version', 'Pre-restore safety snapshot']}
    />
  );
}
