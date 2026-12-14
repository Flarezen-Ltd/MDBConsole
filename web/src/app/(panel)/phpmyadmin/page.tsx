import { AppWindow } from "lucide-react";
import { ComingSoon } from "@/components/panel/coming-soon";

export default function Page() {
  return (
    <ComingSoon
      title="phpMyAdmin"
      description="Browser-based SQL client."
      icon={AppWindow}
      features={['One-click enable', 'Served behind panel login', 'One-click auto sign-on', 'Temporary per-login credentials']}
    />
  );
}
