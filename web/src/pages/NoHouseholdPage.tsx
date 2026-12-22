import { useAuth } from "../auth/AuthContext";
import { BottomBar, Note, PillButton, Screen, Wordmark, useShellChrome } from "../ui/kit";

export function NoHouseholdPage() {
  useShellChrome();
  const { me, signOut } = useAuth();
  return (
    <Screen>
      <header className="flex h-11 items-center px-6">
        <Wordmark />
      </header>
      <div className="flex flex-col gap-2 px-6 pt-3.5">
        <h1 className="font-display text-[42px] leading-[48px] tracking-[-0.02em]">
          No house
          <br />
          yet
        </h1>
        <Note>{me?.user.name || "This account"} is signed in but not assigned to a house. An administrator has to add it.</Note>
      </div>
      <div className="min-h-6 grow" />
      <BottomBar>
        <PillButton look="outline" onClick={() => void signOut()}>
          Sign out
        </PillButton>
      </BottomBar>
    </Screen>
  );
}
