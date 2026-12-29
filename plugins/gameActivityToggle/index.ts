import { RestAPI } from "@api/RestAPI";
import { definePluginSettings, Settings } from "@api/Settings";
import { addUserAreaButton, openUserAreaButtonMenu, updateUserAreaButton } from "@api/UserArea";
import { getUserSettingLazy, onUserSettingsChange } from "@api/UserSettings";
import { Devs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

const ShowCurrentGame = getUserSettingLazy<boolean>("status", "showCurrentGame")!;
const BUTTON_ID = "game-activity-toggle";

const settings = definePluginSettings({
    oldIcon: {
        type: OptionType.BOOLEAN,
        description: "Use the old icon style before Discord icon redesign",
        default: false,
        onChange: refreshButton,
    },
    location: {
        type: OptionType.SELECT,
        description: "Where to show the game activity toggle button",
        options: [
            { label: "Next to Mute/Deafen", value: "PANEL", default: true },
            { label: "Equicord Toolbox", value: "TOOLBOX" },
        ],
        onChange: registerButton,
        hidden: () => !Settings.plugins.EquicordToolbox?.enabled,
    },
});

let started = false;
let removeSlot: (() => void) | undefined;
let removeSettingsListener: (() => void) | undefined;
let spotifyAccounts: Connection[] = [];
let spotifyRequest = 0;

function toggleActivity() {
    void ShowCurrentGame.updateSetting(old => old === false);
}

function buttonState() {
    const showGameActivity = ShowCurrentGame.getSetting() !== false;
    return {
        icon: settings.store.oldIcon
            ? "icons/Joystick.svg"
            : showGameActivity ? "equicord/user-area/game-controller.svg" : "equicord/user-area/game-controller-slash.svg",
        tooltip: showGameActivity ? "Disable Game Activity" : "Enable Game Activity",
        slash: settings.store.oldIcon && !showGameActivity,
        contextMenu: true,
        redGlow: !showGameActivity,
    };
}

function refreshButton() {
    if (started && removeSlot) updateUserAreaButton(BUTTON_ID, buttonState());
}

function resetSpotifyAccounts() {
    spotifyRequest++;
    spotifyAccounts = [];
}

function spotifyMenu(): Equicord.UiMenuItem[] {
    return spotifyAccounts.map(account => {
        const checked = Boolean(account.show_activity);
        return {
            id: `vc-toggle-spotify-${account.id}`,
            label: spotifyAccounts.length === 1 ? "Share Spotify Activity" : `Share Spotify Activity (${account.name})`,
            checked,
            action() {
                if (!started || !removeSlot || !spotifyAccounts.includes(account) || Boolean(account.show_activity) !== checked) return;
                account.show_activity = !checked;
                RestAPI.patch({ url: `/users/@me/connections/${account.type}/${account.id}`, body: { show_activity: !checked } })
                    .catch(() => { account.show_activity = checked; });
            },
        };
    });
}

async function openSpotifyMenu(): Promise<void> {
    const request = ++spotifyRequest;
    const response = await RestAPI.get<Connection[]>("/users/@me/connections").catch(() => null);
    if (!started || !removeSlot || request !== spotifyRequest || !Array.isArray(response?.body)) return;
    spotifyAccounts = response.body.filter(c => c.type === "spotify" && !c.revoked);
    if (spotifyAccounts.length) openUserAreaButtonMenu(BUTTON_ID, spotifyMenu);
}

function registerButton() {
    removeSlot?.();
    removeSlot = undefined;
    if (!started || settings.store.location === "TOOLBOX") return;
    removeSlot = addUserAreaButton(BUTTON_ID, {
        ...buttonState(),
        onClick: toggleActivity,
        onContextMenu: () => {
            void openSpotifyMenu();
        },
    });
}

interface Connection {
    id: string;
    type: string;
    name?: string;
    revoked?: boolean;
    show_activity?: boolean;
}

definePlugin({
    name: "GameActivityToggle",
    description: "Adds a button next to the mic and deafen button to toggle game activity. Right click it to toggle Spotify activity.",
    tags: ["Activity", "Shortcuts"],
    authors: [Devs.Nuckyz, Devs.RuukuLada],
    isVencord: true,
    settings,

    toolboxActions() {
        if (settings.store.location !== "TOOLBOX") return null;
        return { "Enable Game Activity": { checked: ShowCurrentGame.getSetting() !== false, action: toggleActivity } };
    },

    start() {
        started = true;
        registerButton();
        removeSettingsListener = onUserSettingsChange(refreshButton);
    },

    gateway: {
        READY: resetSpotifyAccounts,
        USER_CONNECTIONS_UPDATE: resetSpotifyAccounts,
    },

    stop() {
        started = false;
        removeSlot?.();
        removeSlot = undefined;
        removeSettingsListener?.();
        removeSettingsListener = undefined;
        resetSpotifyAccounts();
    },
});
