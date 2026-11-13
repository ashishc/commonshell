import { ScreenHeader } from "./PhoneUi";
import { TeamPanel } from "./TeamPanel";

// The phone's Team tab: your teams, their members and roles, invites, and the
// shared library, read and changed on the Mac over the link (see pwa/shim.ts).
// Actions that take a folder on the Mac aren't offered here.

export function PhoneTeam(): React.JSX.Element {
  return (
    <div data-testid="phone-team" className="mx-auto flex w-full max-w-xl flex-col gap-6 px-4 pb-10">
      <ScreenHeader title="Team" subtitle="Your teams, members and shared library" />
      <TeamPanel phone />
    </div>
  );
}
