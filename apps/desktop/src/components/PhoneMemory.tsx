import { ScreenHeader } from "./PhoneUi";
import { DashboardStrip } from "./DashboardStrip";
import { KnowledgePanel } from "./KnowledgePanel";

// The phone's Memory tab: the same dashboard numbers and Knowledge screens as the
// desktop, read from the Mac over the link (see pwa/shim.ts). Every screen
// lays out for a narrow width; the desktop's Teams sharing lives on the Mac.

export function PhoneMemory(): React.JSX.Element {
  return (
    <div data-testid="phone-memory" className="mx-auto flex w-full max-w-xl flex-col gap-6 px-4 pb-10">
      <ScreenHeader title="Memory" subtitle="What your agents learned, and what it saved you" />
      <DashboardStrip />
      <KnowledgePanel phone />
    </div>
  );
}
