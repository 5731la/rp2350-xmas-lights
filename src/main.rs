//! This example tests the RP Pico 2 W onboard LED.
//!
//! It does not work with the RP Pico 2 board. See `blinky.rs`.

#![no_std]
#![no_main]

use cyw43_pio::{PioSpi, RM2_CLOCK_DIVIDER};
use defmt::*;
use embassy_executor::Spawner;
use embassy_rp::bind_interrupts;
use embassy_rp::gpio::{Level, Output};
use embassy_rp::peripherals::{DMA_CH0, PIO0};
use embassy_rp::pio::{InterruptHandler, Pio};
use embassy_time::{Duration, Timer};
use embassy_net::{Config, StackResources};
use static_cell::StaticCell;
use embassy_rp::clocks::RoscRng;
use cyw43::JoinOptions;
use {defmt_rtt as _, panic_probe as _};
// use embedded_io_async::Write;

// [dumb boilerplate]

// Program metadata for `picotool info`.
// This isn't needed, but it's recommended to have these minimal entries.
#[unsafe(link_section = ".bi_entries")]
#[used]
pub static PICOTOOL_ENTRIES: [embassy_rp::binary_info::EntryAddr; 4] = [
    embassy_rp::binary_info::rp_program_name!(c"Blinky Example"),
    embassy_rp::binary_info::rp_program_description!(
        c"This example tests the RP Pico 2 W's onboard LED, connected to GPIO 0 of the cyw43 \
        (WiFi chip) via PIO 0 over the SPI bus."
    ),
    embassy_rp::binary_info::rp_cargo_version!(),
    embassy_rp::binary_info::rp_program_build_attribute!(),
];

bind_interrupts!(struct Irqs {
    PIO0_IRQ_0 => InterruptHandler<PIO0>;
});

#[embassy_executor::task]
async fn cyw43_task(runner: cyw43::Runner<'static, Output<'static>, PioSpi<'static, PIO0, 0, DMA_CH0>>) -> ! {
    runner.run().await
}

#[embassy_executor::task]
async fn net_task(mut runner: embassy_net::Runner<'static, cyw43::NetDriver<'static>>) -> ! {
    runner.run().await
}

// [/ dumb boilerplate]

const WIFI_NETWORK: &str = env!("WPA_SSID"); // change to your network SSID
const WIFI_PASSWORD: &str = env!("WPA_PSK"); // change to your network password

#[embassy_executor::main]
async fn main(spawner: Spawner) {
    let peripherals: embassy_rp::Peripherals = embassy_rp::init(Default::default());
    // let fw: &[u8; 0] = include_bytes!("../../../../cyw43-firmware/43439A0.bin");
    // let clm: &[u8; 0] = include_bytes!("../../../../cyw43-firmware/43439A0_clm.bin");

    // yarrrrng
    let mut rng: RoscRng = RoscRng;

    // To make flashing faster for development, you may want to flash the firmwares independently
    // at hardcoded addresses, instead of baking them into the program with `include_bytes!`:
    //     probe-rs download ../../cyw43-firmware/43439A0.bin --binary-format bin --chip RP235x --base-address 0x10100000
    //     probe-rs download ../../cyw43-firmware/43439A0_clm.bin --binary-format bin --chip RP235x --base-address 0x10140000
    let fw: &[u8] = unsafe { core::slice::from_raw_parts(0x10100000 as *const u8, 230321) };
    let clm: &[u8] = unsafe { core::slice::from_raw_parts(0x10140000 as *const u8, 4752) };

    // boilerplate?
    let pwr = Output::new(peripherals.PIN_23, Level::Low);
    let cs = Output::new(peripherals.PIN_25, Level::High);
    let mut pio = Pio::new(peripherals.PIO0, Irqs);
    let spi = PioSpi::new(
        &mut pio.common,
        pio.sm0,
        // SPI communication won't work if the speed is too high, so we use a divider larger than `DEFAULT_CLOCK_DIVIDER`.
        // See: https://github.com/embassy-rs/embassy/issues/3960.
        RM2_CLOCK_DIVIDER,
        pio.irq0,
        cs,
        peripherals.PIN_24,
        peripherals.PIN_29,
        peripherals.DMA_CH0,
    );

    // wifi object initializing boilerplate 
    static STATE: StaticCell<cyw43::State> = StaticCell::new();
    let state = STATE.init(cyw43::State::new());
    let (net_device, mut control, runner) = cyw43::new(state, pwr, spi, fw).await;
    let _ = spawner.spawn(cyw43_task(runner));

    // some firmware blob interaction, load to wifi chip
    control.init(clm).await;
    control
        .set_power_management(cyw43::PowerManagementMode::PowerSave)
        .await;


    // wifi init
    // https://github.com/embassy-rs/embassy/blob/989efb9852c193d80e57d224a45f8080e5042267/examples/rp/src/bin/wifi_tcp_server.rs#L84
    let config: Config = Config::dhcpv4(Default::default());

    // Generate random seed
    let seed: u64 = rng.next_u64();

    // Init network stack
    static RESOURCES: StaticCell<StackResources<3>> = StaticCell::new();
    let (stack, runner) = embassy_net::new(net_device, config, RESOURCES.init(StackResources::new()), seed);
   
    // start async network stack handler?
    unwrap!(spawner.spawn(net_task(runner)));

    while let Err(err) = control
        .join(WIFI_NETWORK, JoinOptions::new(WIFI_PASSWORD.as_bytes()))
        .await
    {
        info!("join failed with status={}", err.status);
    }

    info!("waiting for link...");
    stack.wait_link_up().await;

    info!("waiting for DHCP...");
    stack.wait_config_up().await;

    // And now we can use it!
    info!("Stack is up!");

    info!("IP addr = {}", unwrap!(stack.config_v4()));


    let mut rx_buffer: [u8; 4096] = [0; 4096];
    let mut tx_buffer: [u8; 4096] = [0; 4096];
    
    // Create an LED pin for the onboard LED (GPIO 0 of the cyw43 chip)
    let mut led = Output::new(peripherals.PIN_0, Level::Low);
    
    loop {
        let mut socket: embassy_net::tcp::TcpSocket<'_> = embassy_net::tcp::TcpSocket::new(stack, &mut rx_buffer, &mut tx_buffer);
        socket.set_timeout(Some(Duration::from_secs(10)));

        led.set_low();
        info!("Connecting...");
        let host_addr: core::net::Ipv4Addr = embassy_net::Ipv4Address::new(192, 168, 100, 172);
        if let Err(e) = socket.connect((host_addr, 1234)).await {
            warn!("connect error: {:?}", e);
            continue;
        }
        info!("Connected to {:?}", socket.remote_endpoint());
        led.set_high();

        let msg = b"Hello world!\n";
        loop {
            if let Err(e) = socket.write(msg).await {
                warn!("write error: {:?}", e);
                break;
            }
            info!("txd: {}", core::str::from_utf8(msg).unwrap());
            Timer::after_secs(1).await;
        }
    }
}
