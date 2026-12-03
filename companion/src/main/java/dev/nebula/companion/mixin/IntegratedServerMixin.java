package dev.nebula.companion.mixin;

import java.io.IOException;
import java.net.InetAddress;
import java.nio.file.Files;
import java.nio.file.Path;
import net.minecraft.server.ServerNetworkIo;
import net.minecraft.server.integrated.IntegratedServer;
import net.minecraft.world.GameMode;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Unique;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.Redirect;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(IntegratedServer.class)
abstract class IntegratedServerMixin {
    @Unique
    private Path nebula$lanPortFile;

    @Redirect(
        method = "openToLan",
        at = @At(
            value = "INVOKE",
            target = "Lnet/minecraft/server/ServerNetworkIo;bind(Ljava/net/InetAddress;I)V"
        )
    )
    private void nebula$bindPrivateWorld(ServerNetworkIo network, InetAddress requestedAddress, int port)
        throws IOException {
        InetAddress loopback = InetAddress.getByAddress(new byte[] {127, 0, 0, 1});
        network.bind(loopback, port);
        network.getServer().setOnlineMode(false);
    }

    @Inject(method = "openToLan", at = @At("RETURN"))
    private void nebula$publishPort(GameMode gameMode, boolean cheatsAllowed, int port,
                                  CallbackInfoReturnable<Boolean> callback) {
        if (!callback.getReturnValueZ()) {
            return;
        }
        IntegratedServer server = (IntegratedServer) (Object) this;
        nebula$lanPortFile = server.getRunDirectory().resolve(".nebula-lan-port");
        try {
            Files.writeString(nebula$lanPortFile, Integer.toString(port));
        } catch (IOException error) {
            System.getLogger("Nebula Companion").log(
                System.Logger.Level.WARNING, "Could not write the LAN port for Nebula.", error
            );
        }
    }

    @Inject(method = "shutdown", at = @At("HEAD"))
    private void nebula$clearPort(CallbackInfo callback) {
        if (nebula$lanPortFile == null) {
            return;
        }
        try {
            Files.deleteIfExists(nebula$lanPortFile);
        } catch (IOException error) {
            System.getLogger("Nebula Companion").log(
                System.Logger.Level.WARNING, "Could not clear the LAN port for Nebula.", error
            );
        }
    }
}
