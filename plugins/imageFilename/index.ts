import { definePluginSettings } from "@api/Settings";
import { MessageStore, SelectedChannelStore } from "@api/Stores";
import { copyToClipboard } from "@utils/clipboard";
import { Devs } from "@utils/constants";
import { showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    showFullUrl: {
        description: "Show the full URL of the image instead of just the file name. Always enabled for GIFs because they usually have no meaningful file name",
        type: OptionType.BOOLEAN,
        default: false,
    },
});

function imageTitle(src?: string, filename?: string) {
    if (typeof src !== "string" || !src) return;
    try {
        const url = new URL(src);
        if (!["https:", "http:"].includes(url.protocol) || url.username || url.password) return;
        const path = decodeURIComponent(url.pathname.slice(url.pathname.lastIndexOf("/") + 1));
        if (path.startsWith("SPOILER_") || filename?.startsWith("SPOILER_")) return;
        const name = filename || path;
        const gifHost = /(?:^|\.)(?:tenor|giphy|imgur)\.com$/i.test(url.hostname);
        if (!gifHost && !/\.(?:png|jpe?g|gif|webp|avif)$/i.test(name)) return;
        return gifHost || settings.store.showFullUrl ? src : name;
    } catch {
        return;
    }
}

definePlugin({
    name: "ImageFilename",
    description: "Show image filenames and GIF links in the message hover menu.",
    tags: ["Media", "Utility"],
    authors: [Devs.Ven],
    isVencord: true,
    settings,

    contextMenus: {
        "image-context"(children, { channelId, attachmentId }) {
            const channel = channelId || SelectedChannelStore.getChannelId();
            if (!channel || !attachmentId) return;
            for (const message of MessageStore.getMessages(channel)) {
                const file = message.attachments?.find((item: { id: string; }) => item.id === attachmentId);
                if (!file || file.spoiler) continue;
                const label = imageTitle(file.url ?? file.proxy_url, file.filename);
                if (!label) return;
                children.push([{
                    id: "image-filename", label, icon: "icons/Copy.svg",
                    onClick() {
                        if (copyToClipboard?.(label)) showToast?.("Copied", "success");
                    },
                }]);
                return;
            }
        },
    },

    messagePopoverButton: {
        icon: "icons/Image.svg",
        render(message) {
            const msg = message.attachments || message.embeds ? message : MessageStore.getMessage(message.channel_id, message.id);
            if (!msg) return null;
            const titles = new Set<string>();
            for (const file of msg.attachments ?? []) {
                if (file.spoiler) continue;
                const title = imageTitle(file.url ?? file.proxy_url, file.filename);
                if (title) titles.add(title);
            }
            for (const embed of msg.content?.includes("||") ? [] : msg.embeds ?? []) {
                const title = imageTitle(embed.type === "gifv" ? embed.url : embed.image?.url ?? embed.url ?? embed.thumbnail?.url);
                if (title) titles.add(title);
            }
            if (!titles.size) return null;
            const label = [...titles].join("\n");
            return {
                label,
                icon: "icons/Image.svg",
                onClick() {
                    if (copyToClipboard?.(label)) showToast?.("Copied", "success");
                },
            };
        },
    },

    renderMessageAccessory({ message }) {
        const images = new Map<string, string>();
        function add(src: unknown, filename?: string) {
            if (typeof src !== "string" || images.has(src) || images.size >= 10) return;
            const title = imageTitle(src, filename);
            if (title) images.set(src, title);
        }
        for (const file of message?.attachments ?? []) {
            if (!file.spoiler) add(file.url ?? file.proxy_url, file.filename);
        }
        if (!message?.content?.includes("||")) {
            for (const embed of message?.embeds ?? []) {
                if (embed.type === "gifv") add(embed.url);
                else add(embed.image?.url ?? (embed.type === "image" ? embed.url : undefined));
            }
        }
        if (!images.size) return null;
        return {
            type: "row", gap: 6, wrap: true,
            children: Array.from(images.values(), (tooltip, i): Equicord.UiNode => ({
                type: "text", color: "muted", text: images.size === 1 ? "Image" : "Image " + (i + 1), tooltip,
            })),
        };
    },
});
