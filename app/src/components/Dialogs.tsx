import { useUi } from "../store/ui";
import { AddUrlDialog } from "../dialogs/AddUrlDialog";
import { CompleteDialog } from "../dialogs/CompleteDialog";
import { GrabberDialog } from "../dialogs/GrabberDialog";
import { OptionsDialog } from "../dialogs/OptionsDialog";
import { ProgressDialog } from "../dialogs/ProgressDialog";
import { PropertiesDialog } from "../dialogs/PropertiesDialog";
import { SchedulerDialog } from "../dialogs/SchedulerDialog";

export function Dialogs() {
  const dialog = useUi((s) => s.dialog);
  if (!dialog) return null;
  switch (dialog.kind) {
    case "add": return <AddUrlDialog key={dialog.url ?? ""} initialUrl={dialog.url} />;
    case "options": return <OptionsDialog />;
    case "scheduler": return <SchedulerDialog />;
    case "grabber": return <GrabberDialog />;
    case "progress": return <ProgressDialog id={dialog.id} />;
    case "complete": return <CompleteDialog id={dialog.id} />;
    case "properties": return <PropertiesDialog id={dialog.id} />;
  }
}
