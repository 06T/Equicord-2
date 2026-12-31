import { definePluginSettings } from "@api/Settings";
import { RelationshipStore, UserStore } from "@api/Stores";
import { addUserAreaButton, updateUserAreaButton } from "@api/UserArea";
import { Devs, EquicordDevs } from "@utils/constants";
import { avatarUrlFor } from "@utils/mentionAccessory";
import { openModal } from "@utils/modal";
import { openUserProfile } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    showPanel: {
        description: "Show spectator avatars and the count above the voice controls. When off, show the count beside the eye icon.",
        type: OptionType.BOOLEAN,
        default: true,
        onChange: refresh,
    },
});

interface Stream {
    stream_key: string;
    viewer_ids?: string[];
}

interface Spectator {
    id: string;
    name: string;
    src?: string;
}

const button = "stream-viewers";
const MAX_AVATARS = 12;
let removeButton: (() => void) | undefined;
let panel: Equicord.CustomModalHandle | undefined;
let streamKey = "";
let viewers: string[] = [];

function spectators() {
    return viewers.flatMap(id => {
        const user = UserStore.getUser(id);
        if (!user) return [];
        const name = RelationshipStore.getRelationship(id)?.nickname || user.global_name || user.username;
        return [{ id, name }];
    });
}

function renderPanel(users: Spectator[]): Equicord.UiNode {
    if (!viewers.length) return { type: "text", text: "No spectators", color: "muted" };
    const avatars: Equicord.UiNode[] = users.map(({ id, name, src }) => ({
        type: "row", gap: 0, action: id, tooltip: name,
        children: [{ type: "avatar", userId: id, name, src, size: 24 }],
    }));
    const row: Equicord.UiNode[] = [];
    if (avatars.length) row.push({ type: "row", avatarOverlap: 8, gap: 0, wrap: true, children: avatars });
    const more = viewers.length - users.length;
    if (more) row.push({
        type: "row", action: "more", children: [{ type: "text", text: "+" + more, color: "muted" }],
    });
    return {
        type: "row", gap: 8, wrap: true, children: [
            { type: "text", text: `Spectators (${viewers.length})`, size: 13, weight: 600 },
            { type: "row", gap: 8, wrap: true, children: row },
        ],
    };
}

function renderList(users: Spectator[] = spectators(), preview = false): Equicord.UiNode {
    if (!viewers.length) return { type: "text", text: "No spectators", color: "muted" };
    const missing = viewers.length - users.length;
    const children: Equicord.UiNode[] = [{ type: "text", text: `Spectators (${viewers.length})` }];
    for (const { id, name, src } of users) {
        children.push({
            type: "row", gap: 6, action: preview ? undefined : id, hover: !preview, children: [
                { type: "avatar", userId: id, name, src, size: preview ? 16 : 28 },
                { type: "text", text: name },
            ],
        });
    }
    if (missing) children.push({ type: "text", text: "+" + missing, color: "muted" });
    return preview
        ? { type: "stack", gap: 6, children }
        : { type: "scroll", id: button, maxHeight: 360, gap: 6, children };
}

function openSpectator(id: string) {
    if (viewers.includes(id)) openUserProfile?.(id);
}

function openViewers() {
    if (panel || !streamKey) return;
    const modal = openModal({
        title: "Stream Spectators",
        body: renderList(),
        onAction: openSpectator,
        onClose() {
            if (panel === modal) panel = undefined;
        },
    });
    if (modal.native) panel = modal;
}

function refresh() {
    if (!streamKey) return;
    const users = spectators();
    const preview = users.slice(0, MAX_AVATARS).map(user => ({ ...user, src: avatarUrlFor(user.id).url }));
    const names = users.map(user => user.name);
    if (names.length < viewers.length) names.push("+" + (viewers.length - names.length));
    const meta = {
        label: String(viewers.length), showLabel: !settings.store.showPanel,
        icon: "icons/Eye.svg", tooltip: viewers.length ? [`Spectators (${viewers.length})`, ...names].join("\n") : "No spectators",
        panel: settings.store.showPanel ? renderPanel(preview) : null,
        tooltipNode: renderList(preview, true),
        onClick({ action }: Equicord.UiClickEvent) {
            if (!action || action === "more") openViewers();
            else openSpectator(action);
        },
    };
    if (removeButton) updateUserAreaButton(button, meta);
    else removeButton = addUserAreaButton(button, meta);
    panel?.update({ body: renderList(users) });
}

function clear() {
    streamKey = "";
    viewers = [];
    removeButton?.();
    removeButton = undefined;
    panel?.close();
    panel = undefined;
}

function update({ stream_key, viewer_ids }: Stream) {
    const self = UserStore.getCurrentUser()?.id;
    if (!self || typeof stream_key !== "string" || stream_key.split(":").at(-1) !== self) return;
    if (streamKey !== stream_key) {
        clear();
        streamKey = stream_key;
    }
    if (Array.isArray(viewer_ids)) viewers = [...new Set(viewer_ids.filter(id => /^\d+$/.test(id) && id !== self))];
    refresh();
}

definePlugin({
    name: "WhosWatching",
    description: "See who is watching your screen share from the user area.",
    tags: ["Activity"],
    authors: [EquicordDevs.Fres, Devs.thororen],
    settings,
    gateway: {
        READY: clear,
        USER_UPDATE: refresh,
        RELATIONSHIP_ADD: refresh,
        RELATIONSHIP_UPDATE: refresh,
        RELATIONSHIP_REMOVE: refresh,
        STREAM_CREATE: update,
        STREAM_UPDATE: update,
        STREAM_DELETE({ stream_key }: Stream) {
            if (stream_key === streamKey) clear();
        },
        VOICE_STATE_UPDATE({ user_id, channel_id, self_stream }) {
            if (user_id === UserStore.getCurrentUser()?.id && (!channel_id || self_stream === false)) clear();
        },
    },
    stop: clear,
});
