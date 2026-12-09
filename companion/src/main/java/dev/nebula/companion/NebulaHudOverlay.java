package dev.nebula.companion;

import dev.nebula.companion.NebulaOverlayBridge.OverlayToast;
import java.util.List;
import net.minecraft.client.MinecraftClient;
import net.minecraft.client.font.TextRenderer;
import net.minecraft.client.gui.DrawContext;

public final class NebulaHudOverlay {
    private static final int BG_CARD = 0xC810131C;
    private static final int ACCENT = 0xFF7C3AED;
    private static final int MUTED = 0xFF94A3B8;

    private NebulaHudOverlay() {}

    public static void render(DrawContext context) {
        MinecraftClient client = MinecraftClient.getInstance();
        if (client.options.hudHidden || client.currentScreen != null) {
            return;
        }
        TextRenderer textRenderer = client.textRenderer;
        int screenW = client.getWindow().getScaledWidth();
        int y = 10;

        int unreadAndInvites = NebulaOverlayBridge.notificationCount();
        if (unreadAndInvites > 0) {
            String pill = "Nebula [F8] · " + unreadAndInvites + " new";
            int pillW = textRenderer.getWidth(pill) + 16;
            int pillX = screenW - pillW - 10;
            context.fill(pillX, y, pillX + pillW, y + 18, BG_CARD);
            context.fill(pillX, y, pillX + 3, y + 18, ACCENT);
            context.drawTextWithShadow(textRenderer, pill, pillX + 8, y + 5, 0xFFFFFFFF);
            y += 24;
        }

        List<OverlayToast> toasts = NebulaOverlayBridge.visibleToasts();
        int maxShown = Math.min(toasts.size(), 3);
        for (int i = 0; i < maxShown; i++) {
            OverlayToast toast = toasts.get(i);
            String title = toast.title.length() > 36
                ? toast.title.substring(0, 33) + "..." : toast.title;
            String detail = toast.detail.length() > 38
                ? toast.detail.substring(0, 35) + "..." : toast.detail;
            int boxW = Math.max(
                160,
                Math.max(textRenderer.getWidth(title), textRenderer.getWidth(detail)) + 18);
            int boxH = detail.isEmpty() ? 22 : 34;
            int boxX = screenW - boxW - 10;
            context.fill(boxX, y, boxX + boxW, y + boxH, BG_CARD);
            context.fill(boxX, y, boxX + 3, y + boxH, ACCENT);
            context.drawTextWithShadow(textRenderer, title, boxX + 9, y + 6, 0xFFFFFFFF);
            if (!detail.isEmpty()) {
                context.drawTextWithShadow(textRenderer, detail, boxX + 9, y + 19, MUTED);
            }
            y += boxH + 6;
        }
    }
}
