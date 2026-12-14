import { Users } from "lucide-react";
import { ComingSoon } from "@/components/panel/coming-soon";

export default function Page() {
  return (
    <ComingSoon
      title="Users & Access"
      description="Database users, hosts and privileges."
      icon={Users}
      features={['Create / edit / delete users', 'Host restrictions (IP, subnet)', 'Privilege presets & custom grants', 'Require SSL', 'Resource limits', 'Firewall integration']}
    />
  );
}
