import { SlidersHorizontal } from "lucide-react";
import { ComingSoon } from "@/components/panel/coming-soon";

export default function Page() {
  return (
    <ComingSoon
      title="Configuration"
      description="Tune every MariaDB variable."
      icon={SlidersHorizontal}
      features={['Searchable variables table', 'Typed inputs with validation', 'Apply live with SET GLOBAL', 'Raw my.cnf editor', 'Validate & auto-rollback', 'Change history with diff']}
    />
  );
}
