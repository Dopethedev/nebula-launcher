package dev.nebula.companion;

import com.google.gson.Gson;
import com.google.gson.JsonSyntaxException;
import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;
import java.util.ArrayList;
import java.util.Collections;
import java.util.HashMap;
import java.util.Iterator;
import java.util.List;
import java.util.Map;
import java.util.concurrent.atomic.AtomicLong;
import net.minecraft.client.MinecraftClient;
import net.minecraft.server.integrated.IntegratedServer;
import net.minecraft.util.NetworkUtils;

public final class NebulaOverlayBridge {
    private static final Gson GSON = new Gson();
    private static final String SESSION_TOKEN = readSessionToken();
    private static final long POLL_INTERVAL_MS = 350L;
    private static final long TOAST_DURATION_MS = 5500L;
    private static final AtomicLong ACTION_SEQ = new AtomicLong(1);

    private static long lastReadMs = 0L;
    private static OverlayState cachedState = new OverlayState();
    private static final Map<Long, Long> seenToastTimes = new HashMap<>();

    private NebulaOverlayBridge() {}

    public static synchronized OverlayState state() {
        long now = System.currentTimeMillis();
        if (now - lastReadMs < POLL_INTERVAL_MS) {
            return cachedState;
        }
        lastReadMs = now;
        Path statePath = overlayDir().resolve("state.json");
        if (!Files.isRegularFile(statePath)) {
            cachedState = new OverlayState();
            return cachedState;
        }
        try {
            String raw = Files.readString(statePath);
            OverlayState parsed = GSON.fromJson(raw, OverlayState.class);
            if (parsed != null) {
                parsed.normalize();
                cachedState = parsed;
                for (OverlayToast toast : parsed.toasts) {
                    seenToastTimes.putIfAbsent(toast.id, now);
                }
            }
        } catch (IOException | JsonSyntaxException ignored) {
            // Transient read while launcher is replacing file: keep last valid snapshot.
        }
        // Evict old toast timestamps so map never grows unboundedly.
        Iterator<Map.Entry<Long, Long>> it = seenToastTimes.entrySet().iterator();
        while (it.hasNext()) {
            if (now - it.next().getValue() > 60_000L) {
                it.remove();
            }
        }
        return cachedState;
    }

    public static synchronized List<OverlayToast> visibleToasts() {
        OverlayState s = state();
        long now = System.currentTimeMillis();
        List<OverlayToast> active = new ArrayList<>();
        for (OverlayToast toast : s.toasts) {
            long firstSeen = seenToastTimes.getOrDefault(toast.id, now);
            if (now - firstSeen <= TOAST_DURATION_MS) {
                active.add(toast);
            }
        }
        return active;
    }

    public static int notificationCount() {
        OverlayState s = state();
        int count = s.invites.size();
        for (OverlayFriend friend : s.friends) {
            count += friend.unread;
        }
        return count;
    }

    public static boolean canOpenLanWorld(MinecraftClient client) {
        IntegratedServer server = client.getServer();
        return server != null && !server.isRemote();
    }

    public static boolean shareLocalWorld(MinecraftClient client) {
        IntegratedServer server = client.getServer();
        if (server == null || server.isRemote()) {
            return false;
        }
        int port = NetworkUtils.findLocalPort();
        return server.openToLan(server.getDefaultGameMode(), false, port);
    }

    public static void inviteFriend(String peerId) {
        Map<String, Object> payload = new HashMap<>();
        payload.put("type", "invite_friend");
        payload.put("peer_id", peerId);
        writeAction(payload);
    }

    public static void sendChat(String peerId, String text) {
        String trimmed = text == null ? "" : text.trim();
        if (trimmed.isEmpty()) {
            return;
        }
        Map<String, Object> payload = new HashMap<>();
        payload.put("type", "send_chat");
        payload.put("peer_id", peerId);
        payload.put("text", trimmed);
        writeAction(payload);
    }

    public static void dismissInvite(String peerId) {
        Map<String, Object> payload = new HashMap<>();
        payload.put("type", "dismiss_invite");
        payload.put("peer_id", peerId);
        writeAction(payload);
    }

    public static void markChatRead(String peerId) {
        Map<String, Object> payload = new HashMap<>();
        payload.put("type", "mark_chat_read");
        payload.put("peer_id", peerId);
        writeAction(payload);
    }

    private static String readSessionToken() {
        String token = System.getenv("NEBULA_OVERLAY_TOKEN");
        return token == null ? "" : token.trim();
    }

    private static Path overlayDir() {
        return MinecraftClient.getInstance().runDirectory.toPath().resolve(".nebula-overlay");
    }

    private static void writeAction(Map<String, Object> payload) {
        if (SESSION_TOKEN.isEmpty()) {
            return;
        }
        try {
            Path dir = overlayDir();
            if (Files.isSymbolicLink(dir)) {
                return;
            }
            Path inbox = dir.resolve("inbox");
            if (Files.isSymbolicLink(inbox)) {
                return;
            }
            Files.createDirectories(inbox);
            payload.put("token", SESSION_TOKEN);
            long seq = ACTION_SEQ.getAndIncrement();
            long now = System.currentTimeMillis();
            Path temp = inbox.resolve("." + now + "-" + seq + ".tmp");
            Path dest = inbox.resolve(String.format("%013d-%06d.json", now, seq));
            Files.writeString(temp, GSON.toJson(payload));
            Files.move(temp, dest, StandardCopyOption.REPLACE_EXISTING, StandardCopyOption.ATOMIC_MOVE);
        } catch (IOException error) {
            System.getLogger("Nebula Companion")
                .log(System.Logger.Level.WARNING, "Could not send in-game overlay action.", error);
        }
    }

    public static final class OverlayState {
        public String self_name = "";
        public boolean hosting = false;
        public boolean guest_connected = false;
        public String session_summary = "";
        public List<OverlayFriend> friends = Collections.emptyList();
        public List<OverlayInvite> invites = Collections.emptyList();
        public List<OverlayToast> toasts = Collections.emptyList();

        void normalize() {
            if (self_name == null) self_name = "";
            if (session_summary == null) session_summary = "";
            if (friends == null) friends = Collections.emptyList();
            if (invites == null) invites = Collections.emptyList();
            if (toasts == null) toasts = Collections.emptyList();
            for (OverlayFriend f : friends) {
                if (f.last_messages == null) {
                    f.last_messages = Collections.emptyList();
                }
            }
        }
    }

    public static final class OverlayFriend {
        public String id = "";
        public String name = "";
        public String mc_username = "";
        public String status = "offline";
        public boolean invited = false;
        public int unread = 0;
        public List<OverlayChatLine> last_messages = Collections.emptyList();
    }

    public static final class OverlayChatLine {
        public boolean from_me = false;
        public String text = "";
        public String time_label = "";
    }

    public static final class OverlayInvite {
        public String peer = "";
        public String from_name = "";
        public String world = "";
        public String summary = "";
    }

    public static final class OverlayToast {
        public long id = 0L;
        public String title = "";
        public String detail = "";
    }
}
