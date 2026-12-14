import { Shield } from "lucide-react";
import { ComingSoon } from "@/components/panel/coming-soon";

export default function Page() {
  return (
    <ComingSoon
      title="Firewall"
      description="Manage UFW / firewalld rules."
      icon={Shield}
      features={['UFW on Ubuntu, firewalld on AlmaLinux', 'Allow / deny by port & source', '3306 locked down by default', 'SSH lockout protection', 'Auto-rollback for risky changes']}
    />
  );
}
