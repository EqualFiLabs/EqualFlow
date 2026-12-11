package com.it_nomads.fluttersecurestorage;

import android.content.SharedPreferences;

import org.junit.Test;

import java.io.IOException;
import java.lang.reflect.Proxy;
import java.util.concurrent.Callable;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;
import java.util.concurrent.TimeUnit;

import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;
import static org.junit.Assert.fail;

public class FlutterSecureStorageDurabilityTest {
    private SharedPreferences.Editor editor(Callable<Boolean> commit) {
        return (SharedPreferences.Editor) Proxy.newProxyInstance(
                SharedPreferences.Editor.class.getClassLoader(),
                new Class<?>[]{SharedPreferences.Editor.class},
                (proxy, method, args) -> {
                    if (method.getName().equals("commit")) return commit.call();
                    if (method.getName().equals("apply")) {
                        throw new AssertionError("Asynchronous apply must not be used");
                    }
                    return proxy;
                });
    }

    @Test
    public void writeFailureIsReported() throws Exception {
        try {
            FlutterSecureStorage.commitDurably(editor(() -> false), "write");
            fail("A failed disk write must not report success");
        } catch (IOException expected) {
            assertTrue(expected.getMessage().contains("write"));
        }
    }

    @Test
    public void deleteFailureIsReported() throws Exception {
        try {
            FlutterSecureStorage.commitDurably(editor(() -> false), "delete");
            fail("A failed journal delete must not report success");
        } catch (IOException expected) {
            assertTrue(expected.getMessage().contains("delete"));
        }
    }

    @Test
    public void interruptedWriteIsNotAcknowledgedEarly() throws Exception {
        final CountDownLatch enteredCommit = new CountDownLatch(1);
        final CountDownLatch finishCommit = new CountDownLatch(1);
        final ExecutorService executor = Executors.newSingleThreadExecutor();
        try {
            Future<?> write = executor.submit(() -> {
                FlutterSecureStorage.commitDurably(editor(() -> {
                    enteredCommit.countDown();
                    return finishCommit.await(5, TimeUnit.SECONDS);
                }), "write");
                return null;
            });
            assertTrue(enteredCommit.await(5, TimeUnit.SECONDS));
            assertFalse(write.isDone());
            finishCommit.countDown();
            write.get(5, TimeUnit.SECONDS);
        } finally {
            finishCommit.countDown();
            executor.shutdownNow();
        }
    }
}
