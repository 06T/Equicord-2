import { NavContextMenuPatchCallback } from "@api/ContextMenu";
import { definePluginSettings } from "@api/Settings";
import { GuildStore } from "@api/Stores";
import { getLegacyUserSetting, getUserSettingLazy } from "@api/UserSettings";
import { Devs } from "@utils/constants";
import { openModal } from "@utils/modal";
import definePlugin, { OptionType } from "@utils/types";

interface Folder {
    id?: { value: string } | string | number;
    name?: { value: string } | string;
    guildIds?: string[];
    guild_ids?: string[];
}

interface FolderIcon {
    url: string;
    size: number;
}

const settings = definePluginSettings({
    solidIcon: {
        type: OptionType.BOOLEAN,
        default: false,
        description: "Use a solid background on the background of the image",
    },
    folderIcons: {
        type: OptionType.COMPONENT,
        hidden: true,
        description: "folder icon settings",
        default: {} as Record<string, FolderIcon | null>,
        render: () => null,
    },
});

function openImageModal(folderId: string): void {
    const current = settings.store.folderIcons[folderId];
    let url = current?.url ?? "";
    let size = current?.size ?? 100;
    const body = (): Equicord.UiNode => ({
        type: "stack",
        gap: 8,
        children: [
            { type: "input", id: "cfi-url", value: url, placeholder: "https://example.com/image.png", action: "url" },
            ...(URL.parse(url)?.protocol === "https:" ? [
                { type: "image" as const, src: url, size: 96 * size / 100 },
                { type: "text" as const, text: `Size (${size}%)` },
                { type: "slider" as const, id: "cfi-size", value: size, markers: [25, 50, 100, 150, 200], stickToMarkers: false, action: "size" },
            ] : url ? [{ type: "text" as const, text: "Enter an HTTPS image URL.", color: "danger" }] : []),
        ],
    });
    const modal = openModal({
        title: "Set a New Icon.",
        size: "sm",
        body: body(),
        footer: [
            { label: "Save", action: "save" },
            { label: "Unset", variant: "secondary", action: "unset" },
        ],
        onAction(action, value) {
            if (action === "url") {
                url = value?.trim() ?? "";
                modal.update({ body: body() });
            } else if (action === "size") {
                size = Math.min(200, Math.max(25, Math.round(Number(value) || 100)));
                modal.update({ body: body() });
            } else if (action === "save") {
                if (URL.parse(url)?.protocol !== "https:") return;
                settings.store.folderIcons = { ...settings.store.folderIcons, [folderId]: { url, size } };
                modal.close();
            } else if (action === "unset") {
                if (settings.store.folderIcons[folderId]) {
                    settings.store.folderIcons = { ...settings.store.folderIcons, [folderId]: null };
                }
                modal.close();
            }
        },
    });
}

const folderMenu: NavContextMenuPatchCallback = (children, { guildId, navId }) => {
    const picker = navId === "folder-context";
    if (!picker && !guildId) return;
    const proto = getUserSettingLazy<Folder[]>("guildFolders", "folders").getSetting();
    const folders = proto?.length ? proto : getLegacyUserSetting<Folder[]>("guild_folders", []);
    if (!Array.isArray(folders)) return;
    const choices: Equicord.ContextMenuChildItem[] = [];
    for (const folder of folders) {
        const guilds = folder?.guildIds ?? folder?.guild_ids;
        if (!Array.isArray(guilds) || !guilds.length || (!picker && !guilds.some(id => String(id) === guildId))) continue;
        const id = typeof folder.id === "object" ? folder.id?.value : folder.id;
        if (id == null || !/^-?\d{1,20}$/.test(String(id))) continue;
        const folderId = String(BigInt.asUintN(64, BigInt(id)));
        if (folderId === "0") continue;
        const onClick = () => openImageModal(folderId);
        if (!picker) {
            children.push({ id: "custom-folder-icons", label: "Change Folder Icon", onClick });
            return;
        }
        const name = typeof folder.name === "object" ? folder.name?.value : folder.name;
        const label = name?.trim() || GuildStore.getGuild(String(guilds[0]))?.name || "Folder " + folderId;
        choices.push({ id: "folder-icon-" + folderId, label, onClick });
    }
    if (choices.length) children.push({ id: "custom-folder-icons", label: "Change Folder Icon", children: choices });
};

definePlugin({
    name: "CustomFolderIcons",
    description: "Customize folder icons with any png",
    tags: ["Appearance", "Customisation", "Organisation"],
    authors: [Devs.sadan],
    settings,

    contextMenus: {
        "guild-context": folderMenu,
        "folder-context": folderMenu,
    },
});
