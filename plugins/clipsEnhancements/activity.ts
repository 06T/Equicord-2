import { PresenceStore, UserStore } from "@api/Stores";

export function getApplicationId(activityName: string, tagging: string): string | null {
    if (tagging === "never") return null;

    const me = UserStore.getCurrentUser();
    const presenceActivities = me?.id ? PresenceStore.getPresence(String(me.id))?.activities : undefined;
    const rawActivities: any[] = Array.isArray(presenceActivities) && presenceActivities.length
        ? presenceActivities
        : (PresenceStore.getStatus()?.activities ?? []);

    const validActivities = rawActivities.filter(
        activity => activity?.type === 0 && /^[1-9]\d*$/.test(String(activity.application_id)),
    );
    if (!validActivities.length) return null;

    const title = activityName.trim().toLowerCase().replace(/\s+/g, " ");
    if (title) {
        const words = title.split(" ");
        let match: string | null = null;
        for (const activity of validActivities) {
            if (typeof activity.name !== "string") continue;
            const name = activity.name.trim().toLowerCase().replace(/\s+/g, " ");
            if (name === title) return String(activity.application_id);
            if (name.startsWith(words[0]) || name.endsWith(words[words.length - 1])) {
                match ??= String(activity.application_id);
            }
        }
        if (match) return match;
    }

    return tagging === "always" ? String(validActivities[0].application_id) : null;
}
