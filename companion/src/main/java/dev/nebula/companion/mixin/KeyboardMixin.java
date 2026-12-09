package dev.nebula.companion.mixin;

import dev.nebula.companion.NebulaSocialScreen;
import net.minecraft.client.Keyboard;
import net.minecraft.client.MinecraftClient;
import org.lwjgl.glfw.GLFW;
import org.spongepowered.asm.mixin.Final;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(Keyboard.class)
abstract class KeyboardMixin {
    @Shadow
    @Final
    private MinecraftClient client;

    @Inject(method = "onKey", at = @At("HEAD"), cancellable = true)
    private void nebula$toggleSocialOverlay(
        long window, int key, int scancode, int action, int modifiers, CallbackInfo ci
    ) {
        if (window != client.getWindow().getHandle()) {
            return;
        }
        if (key == GLFW.GLFW_KEY_F8 && action == GLFW.GLFW_PRESS && modifiers == 0) {
            if (client.currentScreen == null) {
                client.setScreen(new NebulaSocialScreen(null));
                ci.cancel();
            } else if (client.currentScreen instanceof NebulaSocialScreen social) {
                social.close();
                ci.cancel();
            }
        }
    }
}
