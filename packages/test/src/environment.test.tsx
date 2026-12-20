import { afterEach, describe, expect, test } from "bun:test";
import { Column, Pressable, Row, Text, View, systemAppearance, viewport, type SystemLocale } from "@tarve/core";
import { cleanup, render } from "./index";

afterEach(cleanup);

const DEFAULTS = { fontScale: 1, reducedMotion: false, pointer: "fine", highContrast: false };

/** The system settings core holds for the process, as the app reads them. */
const settings = (): object => {
  const { fontScale, reducedMotion, pointer } = viewport();
  return { fontScale, reducedMotion, pointer, highContrast: systemAppearance().highContrast };
};

describe("environment", () => {
  test("reduced motion: transitions apply at once natively, and the app reads it; turned off, they animate again", async () => {
    let items = ["b"];
    const view = await render(() => (
      <Column gap={10}>
        <Text id="motion">{viewport().reducedMotion ? "reduce" : "animate"}</Text>
        {items.map((id) => (
          <Pressable key={id} id={id} layout style={{ width: 100, height: 40, transition: { layout: { duration: 100, easing: "linear" } } }} />
        ))}
      </Column>
    ), { environment: { reducedMotion: true } });
    expect(view.getByTestId("motion").text).toBe("reduce");
    items = ["a", "b"];
    await view.rerender();
    expect((await view.box("b"))!.animatedBox).toBeUndefined();
    await view.setEnvironment({ reducedMotion: false });
    expect(view.getByTestId("motion").text).toBe("animate");
    items = ["b"];
    await view.rerender();
    expect((await view.box("b"))!.animatedBox).toBeDefined();
  });

  test("the system text size scales text natively; another render starts at the default size", async () => {
    const height = async (fontScale?: number) => {
      const view = await render(<Text id="label">Scaled</Text>, fontScale ? { environment: { fontScale } } : {});
      const box = (await view.box("label"))!.height;
      view.unmount();
      return box;
    };
    const normal = await height();
    expect(await height(2)).toBeGreaterThan(normal * 1.8);
    expect(await height()).toBe(normal);
  });

  test("cleanup puts the text size, motion, pointer and contrast back: viewport() and the next render's first build read the defaults", async () => {
    await render(() => <Text>{JSON.stringify(settings())}</Text>, { environment: { fontScale: 2, reducedMotion: true, pointer: "coarse", highContrast: true } });
    expect(settings()).toEqual({ fontScale: 2, reducedMotion: true, pointer: "coarse", highContrast: true });
    cleanup();
    expect(settings()).toEqual(DEFAULTS);
    const builds: object[] = [];
    await render(() => {
      builds.push(settings());
      return <Text>second</Text>;
    });
    expect(builds[0]).toEqual(DEFAULTS);
  });

  test("an app that quit itself leaves the defaults behind too", async () => {
    const view = await render(() => <Text>{JSON.stringify(settings())}</Text>, { environment: { fontScale: 2, reducedMotion: true, pointer: "coarse", highContrast: true } });
    expect(view.app.quit()).toBe(true);
    await view.app.closed;
    cleanup();
    expect(settings()).toEqual(DEFAULTS);
  });

  test("cleanup ends a keepRunning render too: its tree is released and the defaults are left behind", async () => {
    const view = await render(() => <Text>{JSON.stringify(settings())}</Text>, { keepRunning: true, environment: { fontScale: 2, reducedMotion: true, pointer: "coarse", highContrast: true } });
    cleanup();
    expect(settings()).toEqual(DEFAULTS);
    expect(() => view.pixels()).toThrow("The headless app is closed");
    const builds: object[] = [];
    const next = await render(() => {
      builds.push(settings());
      return <Text>second</Text>;
    });
    expect(builds[0]).toEqual(DEFAULTS);
    // No render is left open behind it to report its settings again.
    next.unmount();
    expect(settings()).toEqual(DEFAULTS);
    await view.app.closed;
  });

  test("closing one of two renders leaves the other's settings, and the defaults once neither is open", async () => {
    const show = () => <Text>{JSON.stringify(settings())}</Text>;
    const other = await render(show, { environment: { fontScale: 1.5 } });
    const last = await render(show, { environment: { fontScale: 2, reducedMotion: true, pointer: "coarse", highContrast: true } });
    expect(settings()).toEqual({ fontScale: 2, reducedMotion: true, pointer: "coarse", highContrast: true });
    last.unmount();
    expect(settings()).toEqual({ ...DEFAULTS, fontScale: 1.5 });
    other.unmount();
    expect(settings()).toEqual(DEFAULTS);
  });

  test("dark mode and high contrast as the system reports them, changed live", async () => {
    const view = await render(() => {
      const look = systemAppearance();
      return <Text id="look">{`${look.colorScheme} ${look.highContrast ? "more" : "normal"}`}</Text>;
    }, { environment: { colorScheme: "dark" } });
    expect(view.getByTestId("look").text).toBe("dark normal");
    await view.setEnvironment({ colorScheme: "light", highContrast: true });
    expect(view.getByTestId("look").text).toBe("light more");
  });

  test("locale: app.locale() reads it and onLocaleChange hears a change", async () => {
    const view = await render(<Text>locale</Text>, { environment: { locale: "ar-EG" } });
    const locale = await view.app.locale();
    expect(locale.supported && [locale.formatLocale, locale.region, locale.languages.join()]).toEqual(["ar-EG", "EG", "ar-EG"]);
    const heard: string[] = [];
    view.app.onLocaleChange((next: SystemLocale) => heard.push(next.supported ? next.formatLocale : "unsupported"));
    await view.settle();
    await view.setEnvironment({ locale: { languages: ["fr-FR"], formatLocale: "fr-FR", region: "FR", decimalSeparator: "," } });
    expect(heard).toEqual(["ar-EG", "fr-FR"]);
  });

  test("right to left: the window's content lays out from the right", async () => {
    const view = await render(
      <Row>
        <View id="first" style={{ width: 50, height: 20 }} />
        <View id="second" style={{ width: 50, height: 20 }} />
      </Row>,
      { width: 300, height: 100, environment: { direction: "rtl" } },
    );
    const first = (await view.box("first"))!;
    const second = (await view.box("second"))!;
    expect(first.x).toBe(250);
    expect(second.x).toBe(200);
    await view.setEnvironment({ direction: "ltr" });
    expect((await view.box("first"))!.x).toBe(0);
  });

  test("window size and pixel density: viewport() follows a resize, and pixels a new scale", async () => {
    const view = await render(() => <Text id="size">{`${viewport().width}x${viewport().height}`}</Text>, { width: 320, height: 200 });
    expect(view.getByTestId("size").text).toBe("320x200");
    await view.setEnvironment({ width: 500, height: 400 });
    expect(view.getByTestId("size").text).toBe("500x400");
    await view.setEnvironment({ scale: 2 });
    expect([view.pixels().width, view.pixels().height]).toEqual([1000, 800]);
  });

  test("platform: process.platform says what the test asked, until cleanup", async () => {
    const own = process.platform;
    const other = own === "darwin" ? "linux" : "darwin";
    const view = await render(() => <Text id="os">{process.platform}</Text>, { environment: { platform: other } });
    expect(view.getByTestId("os").text).toBe(other);
    await view.setEnvironment({ platform: "android" });
    expect(view.getByTestId("os").text).toBe("android");
    cleanup();
    expect(process.platform).toBe(own);
  });
});
