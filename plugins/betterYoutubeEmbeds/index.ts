import { addMessageAccessory, removeMessageAccessory } from "@api/MessageAccessories";
import { updateMessage } from "@api/MessageUpdater";
import { definePluginSettings } from "@api/Settings";
import { MessageStore } from "@api/Stores";
import { Devs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

const YOUTUBE_EMBED_RE = /^https:\/\/(?:www\.)?youtube\.com\/embed\/([\w-]{11})(?:[?#]|$)/i;

const expandedDescriptions = new Map<string, string>();

function forgetMessage(channelId: string, messageId: string) {
    const prefix = channelId + ":" + messageId + ":";
    for (const key of expandedDescriptions.keys()) {
        if (key.startsWith(prefix)) expandedDescriptions.delete(key);
    }
}

const settings = definePluginSettings({
    fixBlockedEmbeds: {
        type: OptionType.BOOLEAN,
        description: "Restore videos blocked from displaying in Discord, for example by UMG",
        default: true,
        restartNeeded: true,
    },
    blockAds: {
        type: OptionType.BOOLEAN,
        description: "Blocks ads in YouTube embeds and WatchTogether. Video may take some seconds to load, due to YouTube's anti-ad measures",
        default: true,
        restartNeeded: true,
    },
    youtubeDescription: {
        type: OptionType.BOOLEAN,
        description: "Adds descriptions to youtube video embeds",
        default: false,
        restartNeeded: true,
    },
});

function toNocookieEmbedUrl(rawUrl: unknown): string | undefined {
    if (typeof rawUrl !== "string" || !YOUTUBE_EMBED_RE.test(rawUrl)) return;
    const parsed = URL.parse(rawUrl);
    if (!parsed) return;
    parsed.hostname = "www.youtube-nocookie.com";
    return parsed.toString();
}

function rewriteBlockedEmbeds(msg: Record<string, any>) {
    if (!settings.store.fixBlockedEmbeds || !msg || !Array.isArray(msg.embeds) || msg.embeds.length === 0) return;
    let changed = false;
    const nextEmbeds = msg.embeds.map((embed: Record<string, any>) => {
        if (!embed || typeof embed !== "object") return embed;
        let nextEmbed = embed;
        const videoUrl = toNocookieEmbedUrl(embed.video?.url);
        if (videoUrl && videoUrl !== embed.video.url) {
            nextEmbed = { ...nextEmbed, video: { ...nextEmbed.video, url: videoUrl } };
            changed = true;
        }
        const embedUrl = toNocookieEmbedUrl(embed.url);
        if (embedUrl && embedUrl !== embed.url) {
            nextEmbed = { ...nextEmbed, url: embedUrl };
            changed = true;
        }
        return nextEmbed;
    });
    if (changed) {
        return { ...msg, embeds: nextEmbeds };
    }
}

definePlugin({
    name: "BetterYouTubeEmbeds",
    description: "Block ads & bypass UMG blocks",
    tags: ["Media", "Utility"],
    authors: [Devs.coolelectronics, Devs.ImLvna, Devs.Ven, Devs.arHSM],
    isVencord: true,
    isModified: true,
    settings,

    start() {
        if (!settings.store.youtubeDescription && !settings.store.fixBlockedEmbeds) return;
        addMessageAccessory("BetterYouTubeEmbeds", ({ message, channelId, messageId }) => {
            const patch = rewriteBlockedEmbeds(message);
            if (patch) updateMessage(channelId, messageId, { embeds: patch.embeds });
            if (!settings.store.youtubeDescription || !Array.isArray(message.embeds)) return null;
            const rows: Equicord.UiNode[] = [];
            for (const [index, embed] of message.embeds.entries()) {
                if (embed?.type !== "video") continue;
                const description = embed.rawDescription || embed.description;
                if (typeof description !== "string" || !description) continue;
                const preview = Array.from(description).slice(0, 20).join("");
                if (preview === description) {
                    rows.push({ type: "text", text: description });
                    continue;
                }
                const key = `${channelId}:${messageId}:${index}`;
                const expanded = expandedDescriptions.get(key) === description;
                if (!expanded) expandedDescriptions.delete(key);
                rows.push({
                    type: "button",
                    id: `better-youtube-description-${messageId}-${index}`,
                    label: expanded ? "Show less" : preview + "...",
                    tooltip: description,
                    size: "small",
                    variant: "secondary",
                    action: key,
                });
                if (expanded) rows.push({ type: "text", text: description });
            }
            return rows;
        }, undefined, event => {
            const key = event.action;
            if (!key) return;
            const [channelId, messageId, index] = key.split(":");
            if (!expandedDescriptions.delete(key)) {
                const embed = MessageStore.getMessage(channelId, messageId)?.embeds?.[Number(index)];
                const description = embed?.rawDescription || embed?.description;
                if (embed?.type !== "video" || typeof description !== "string") return;
                if (expandedDescriptions.size >= 256) expandedDescriptions.delete(expandedDescriptions.keys().next().value!);
                expandedDescriptions.set(key, description);
            }
            updateMessage(channelId, messageId);
        });
    },

    stop() {
        removeMessageAccessory("BetterYouTubeEmbeds");
        expandedDescriptions.clear();
    },

    gateway: {
        READY() {
            expandedDescriptions.clear();
        },
        MESSAGE_DELETE({ channel_id, id }) {
            forgetMessage(channel_id, id);
        },
        MESSAGE_DELETE_BULK({ channel_id, ids }) {
            for (const id of ids ?? []) forgetMessage(channel_id, id);
        },
    },

    gatewayBefore: {
        MESSAGE_CREATE(data: Record<string, any>) {
            return rewriteBlockedEmbeds(data);
        },
        MESSAGE_UPDATE(data: Record<string, any>) {
            return rewriteBlockedEmbeds(data);
        },
    },
});
