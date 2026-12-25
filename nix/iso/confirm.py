"""Stands in for Doma's prompt while a test makes its image: the owner of a made-up profile says yes."""

import asyncio

from dbus_next.aio import MessageBus
from dbus_next.service import ServiceInterface, method


class Confirm(ServiceInterface):
    def __init__(self):
        super().__init__("os.doma.Confirm1")

    @method()
    def Ask(self, request: "s") -> "s":
        return "yes"


async def main():
    bus = await MessageBus().connect()
    bus.export("/os/doma/Confirm", Confirm())
    await bus.request_name("os.doma.Confirm")
    await bus.wait_for_disconnect()


asyncio.run(main())
