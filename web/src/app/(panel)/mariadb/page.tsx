import { Database } from "lucide-react";
import { ComingSoon } from "@/components/panel/coming-soon";

export default function Page() {
  return (
    <ComingSoon
      title="MariaDB Server"
      description="Install, start, stop and upgrade MariaDB."
      icon={Database}
      features={['Pick any supported version', 'Live install progress & logs', 'Start / stop / restart', 'Galera-ready base config', 'Service & error logs', 'Upgrades with auto-backup']}
    />
  );
}
