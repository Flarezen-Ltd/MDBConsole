import { CloudUpload } from "lucide-react";
import { ComingSoon } from "@/components/panel/coming-soon";

export default function Page() {
  return (
    <ComingSoon
      title="Backups"
      description="Encrypted backups to any S3-compatible storage."
      icon={CloudUpload}
      features={['Multiple S3 destinations', 'Full physical & logical SQL backups', 'Binlog incremental backups', 'Your own schedules', 'Retention policies', 'age encryption + zstd']}
    />
  );
}
