import { Activity } from "lucide-react";
import { ComingSoon } from "@/components/panel/coming-soon";

export default function Page() {
  return (
    <ComingSoon
      title="Monitoring"
      description="Live MariaDB statistics and query analysis."
      icon={Activity}
      features={['QPS / TPS live charts', 'Reads, writes & row operations', 'InnoDB buffer pool & IOPS', 'Connections & threads', 'Process list with kill', 'Slow query log analysis']}
    />
  );
}
