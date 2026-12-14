import { Boxes } from "lucide-react";
import { ComingSoon } from "@/components/panel/coming-soon";

export default function Page() {
  return (
    <ComingSoon
      title="Databases"
      description="Create and manage databases."
      icon={Boxes}
      features={['Create with charset/collation', 'Change collation', 'Sizes & table counts', 'Convert storage engines', 'Optimize / repair tables', 'Safe drop confirmation']}
    />
  );
}
